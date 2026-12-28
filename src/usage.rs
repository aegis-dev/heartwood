//! What Claude's work costs. Claude Code tells the tokens of each step and, at the end, of each model. What a tool or a
//! website costs is worked out from that: what a tool brings stays in the conversation, and is read again in every
//! later step. The numbers are kept beside the chat, outside the tree.

use crate::settings::local_dir;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::path::Path;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

const FILE: &str = "usage.jsonl";

/// Dollars for a million tokens, until Claude Code tells what a model really cost. The others cost a multiple of it.
/// https://platform.claude.com/docs/en/about-claude/pricing, 2026-12-28
fn price(model: &str) -> f64 {
    if model.contains("opus") { 4.0 } else { 2.0 }
}
const WRITE: f64 = 1.25;
const WRITE_FOR_AN_HOUR: f64 = 2.0;
const READ_AGAIN: f64 = 0.05;
const ANSWER: f64 = 5.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Cost {
    pub tokens: f64,
    /// What it would cost without a plan. It weighs what is new, what is read again and what is written.
    pub dollars: f64,
}

impl std::ops::AddAssign for Cost {
    fn add_assign(&mut self, other: Cost) {
        self.tokens += other.tokens;
        self.dollars += other.dollars;
    }
}

impl std::ops::Mul<f64> for Cost {
    type Output = Cost;
    fn mul(self, share: f64) -> Cost {
        Cost { tokens: self.tokens * share, dollars: self.dollars * share }
    }
}

/// What one tool brought from one place, and one model read
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Part {
    pub model: String,
    /// Empty for the instructions, the question and the chat before it
    pub tool: String,
    /// A web address or the name of a document, with the page
    pub place: String,
    pub times: usize,
    /// How long the tool took
    pub seconds: f64,
    pub cost: Cost,
}

/// What each model has cost, in the whole conversation
pub type Totals = HashMap<String, Cost>;

/// What was used for a question so far
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Used {
    pub parts: Vec<Part>,
    /// Known only when the answer is complete
    pub totals: Totals,
}

impl Used {
    pub fn cost(&self) -> Cost {
        sum(self.parts.iter().map(|part| part.cost))
    }

    /// Brings the parts in line with what Claude Code says that each model cost, without the questions before this one
    pub fn settle(&mut self, before: &Totals) {
        let seen = self.cost().dollars;
        let whole = |totals: &Totals| sum(totals.values().copied()).dollars;
        // whether earlier questions are counted depends on the version, and on how the last one ended
        let (all, rest) = (whole(&self.totals), whole(&self.totals) - whole(before));
        let with_earlier = rest >= 0.0 && (rest - seen).abs() < (all - seen).abs();
        for (model, total) in &self.totals {
            let mut total = *total;
            if with_earlier && let Some(before) = before.get(model) {
                total += *before * -1.0;
            }
            let own = |part: &&mut Part| part.model == *model;
            let seen = sum(self.parts.iter_mut().filter(own).map(|part| part.cost));
            if seen.tokens > 0.0 && seen.dollars > 0.0 {
                for part in self.parts.iter_mut().filter(own) {
                    part.cost.tokens *= total.tokens.max(0.0) / seen.tokens;
                    part.cost.dollars *= total.dollars.max(0.0) / seen.dollars;
                }
            } else if total.tokens > 0.0 {
                self.parts.push(Part { model: model.clone(), cost: total, ..Default::default() });
            }
        }
    }
}

pub fn sum(costs: impl Iterator<Item = Cost>) -> Cost {
    costs.fold(Cost::default(), |mut all, cost| {
        all += cost;
        all
    })
}

/// The conversation of Claude, or of a searcher that it sent
#[derive(Default)]
struct Conversation {
    /// The last step, which comes in several lines
    step: String,
    model: String,
    size: f64,
    /// How many tokens of it each part has brought
    held: HashMap<usize, f64>,
    /// What was brought since the last step, by rough size
    new: Vec<(usize, f64)>,
    /// What the last step was about: shares of 1
    about: Vec<(usize, f64)>,
}

/// Listens to Claude Code's output
#[derive(Default)]
pub struct Meter {
    /// By the call that started them, empty for the first
    conversations: HashMap<String, Conversation>,
    calls: HashMap<String, (usize, Instant)>,
    /// The address that was last opened in the user's browser. Links from there count for it.
    browsing: String,
    used: Used,
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

fn number(value: &Value) -> f64 {
    value.as_f64().unwrap_or_default()
}

/// Rough tokens of what a tool returned: only for sharing what several brought at once
fn rough_size(content: &Value) -> f64 {
    match content {
        Value::String(text) => text.len() as f64 / 4.0,
        Value::Array(blocks) => {
            blocks.iter().map(|b| if b["type"] == "image" { 1500.0 } else { rough_size(&b["text"]) }).sum()
        }
        _ => 0.0,
    }
}

impl Meter {
    /// Returns what was used so far, if the line changes that
    pub fn hear(&mut self, line: &Value) -> Option<Used> {
        let inside = text(&line["parent_tool_use_id"]).to_string();
        let blocks = || line["message"]["content"].as_array().into_iter().flatten();
        match text(&line["type"]) {
            "assistant" => {
                self.step(&inside, &line["message"]);
                blocks().filter(|block| block["type"] == "tool_use").for_each(|call| self.call(&inside, call));
            }
            "user" => {
                for result in blocks().filter(|block| block["type"] == "tool_result") {
                    self.end(text(&result["tool_use_id"]));
                    let Some((part, since)) = self.calls.remove(text(&result["tool_use_id"])) else { continue };
                    self.used.parts[part].seconds += since.elapsed().as_secs_f64();
                    let size = rough_size(&result["content"]).max(1.0);
                    self.conversations.entry(inside.clone()).or_default().new.push((part, size));
                }
                return None;
            }
            // only here is the true length of an answer, and only for the first conversation
            "stream_event" if line["event"]["type"] == "message_delta" => {
                let conversation = self.conversations.get(&inside)?;
                let tokens = number(&line["event"]["usage"]["output_tokens"]);
                let dollars = tokens * ANSWER * price(&conversation.model) / 1e6;
                for (part, share) in &conversation.about {
                    self.used.parts[*part].cost += Cost { tokens, dollars } * *share;
                }
            }
            "result" => {
                let models = line["modelUsage"].as_object().into_iter().flatten().map(|(model, used)| {
                    let kinds = ["inputTokens", "outputTokens", "cacheReadInputTokens", "cacheCreationInputTokens"];
                    let tokens = kinds.iter().map(|kind| number(&used[*kind])).sum();
                    (model.clone(), Cost { tokens, dollars: number(&used["costUSD"]) })
                });
                self.used.totals = models.filter(|(_, cost)| cost.tokens > 0.0).collect();
            }
            _ => return None,
        }
        Some(self.used.clone())
    }

    /// The last step of a searcher is its report, which is not in the output. So what it read then is a guess.
    fn end(&mut self, inside: &str) {
        let Some(conversation) = self.conversations.get(inside) else { return };
        let new: f64 = conversation.new.iter().map(|(_, size)| size).sum();
        let usage = json!({"cache_creation_input_tokens": new, "cache_read_input_tokens": conversation.size});
        self.step(inside, &json!({"id": "end", "model": conversation.model, "usage": usage}));
    }

    fn part(&mut self, model: &str, tool: &str, place: &str) -> usize {
        let same = |part: &Part| part.model == model && part.tool == tool && part.place == place;
        self.used.parts.iter().position(same).unwrap_or_else(|| {
            let (model, tool, place) = (model.to_string(), tool.to_string(), place.to_string());
            self.used.parts.push(Part { model, tool, place, ..Default::default() });
            self.used.parts.len() - 1
        })
    }

    fn call(&mut self, inside: &str, call: &Value) {
        let input = &call["input"];
        let model = self.conversations.get(inside).map(|c| c.model.clone()).unwrap_or_default();
        let tool = text(&call["name"]).trim_start_matches("mcp__heartwood__");
        let place = match tool {
            tool if tool.starts_with("mcp__claude-in-chrome__") => {
                match text(&input["url"]) {
                    "" | "back" | "forward" => {}
                    url if url.contains("://") => self.browsing = url.into(),
                    url => self.browsing = format!("https://{url}"),
                }
                self.browsing.clone()
            }
            "open_page" | "open_document" | "zoom" => [text(&input["url"]), text(&input["name"])].concat(),
            _ => String::new(),
        };
        let place = match input["part"].as_u64() {
            Some(page) if !place.is_empty() => format!("{place}, page {page}"),
            _ => place,
        };
        let part = self.part(&model, tool, &place);
        self.used.parts[part].times += 1;
        self.calls.insert(text(&call["id"]).to_string(), (part, Instant::now()));
    }

    /// Claude reads the whole conversation again in each step. What is new belongs to the tools that brought it, and
    /// the rest to those that brought it before.
    fn step(&mut self, inside: &str, message: &Value) {
        let (id, model, usage) = (text(&message["id"]), text(&message["model"]), &message["usage"]);
        // what Claude Code itself says has no model
        if self.conversations.get(inside).is_some_and(|c| c.step == id) || model.starts_with('<') {
            return;
        }
        let written = number(&usage["cache_creation_input_tokens"]);
        let for_an_hour = number(&usage["cache_creation"]["ephemeral_1h_input_tokens"]).min(written);
        let (plain, read) = (number(&usage["input_tokens"]), number(&usage["cache_read_input_tokens"]));
        let fresh = plain + written;
        let price = price(model) / 1e6;
        let fresh_dollars = price * (plain + (written - for_an_hour) * WRITE + for_an_hour * WRITE_FOR_AN_HOUR);

        let start = self.part(model, "", "");
        let conversation = self.conversations.entry(inside.to_string()).or_default();
        (conversation.step, conversation.model) = (id.to_string(), model.to_string());
        let mut new = std::mem::take(&mut conversation.new);
        if new.is_empty() {
            new.push((start, 1.0));
        }
        let all: f64 = new.iter().map(|(_, size)| size).sum();
        new.iter_mut().for_each(|(_, size)| *size /= all);

        let size = fresh + read;
        let grown = (size - conversation.size).max(0.0);
        if size < conversation.size {
            let share = size / conversation.size; // it was summed up
            conversation.held.values_mut().for_each(|held| *held *= share);
        }
        conversation.size = size;
        let first = grown.min(fresh);
        let brought = Cost { tokens: first, dollars: if fresh > 0.0 { fresh_dollars * first / fresh } else { 0.0 } };
        let again = Cost { tokens: size - first, dollars: fresh_dollars - brought.dollars + read * price * READ_AGAIN };
        let before: f64 = conversation.held.values().sum();
        if before == 0.0 {
            self.used.parts[start].cost += again; // an earlier chat that is kept by Claude
        }
        for (part, held) in conversation.held.iter().filter(|_| before > 0.0) {
            self.used.parts[*part].cost += again * (held / before);
        }
        for (part, share) in &new {
            *conversation.held.entry(*part).or_default() += grown * share;
            self.used.parts[*part].cost += brought * *share;
        }
        conversation.about = new;
    }
}

// ---------- what is kept ----------

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Limit {
    /// How much is used
    pub percent: f64,
    /// In seconds since 1970
    pub resets: Option<u64>,
}

/// The limits of the user's Claude plan at one time
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Plan {
    pub at: u64,
    pub five_hours: Option<Limit>,
    pub week: Option<Limit>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Question {
    pub at: u64,
    pub seconds: u64,
    /// The name of a task in `skills::TASKS`, "person" for a step of a run, or "chat"
    pub task: String,
    pub name: String,
    /// Was it answered, or stopped before?
    pub finished: bool,
    pub parts: Vec<Part>,
}

impl Question {
    pub fn cost(&self) -> Cost {
        sum(self.parts.iter().map(|part| part.cost))
    }
}

/// A line of the file
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Entry {
    Question(Question),
    Plan(Plan),
}

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |time| time.as_secs())
}

pub fn read(tree: &Path) -> Vec<Entry> {
    let text = local_dir(tree).ok().and_then(|dir| fs::read_to_string(dir.join(FILE)).ok()).unwrap_or_default();
    text.lines().filter_map(|line| serde_json::from_str(line).ok()).collect()
}

/// Only for looking at, so it may fail
pub fn add(tree: &Path, entry: &Entry) {
    let Ok(dir) = local_dir(tree) else { return };
    fs::create_dir_all(&dir).ok();
    let file = fs::OpenOptions::new().create(true).append(true).open(dir.join(FILE));
    if let (Ok(mut file), Ok(line)) = (file, serde_json::to_string(entry)) {
        file.write_all(format!("{line}\n").as_bytes()).ok();
    }
}

pub fn clear(tree: &Path) -> Result<(), String> {
    let file = local_dir(tree)?.join(FILE);
    if file.exists() {
        fs::remove_file(&file).map_err(|e| format!("Could not remove {}: {e}", file.display()))?;
    }
    Ok(())
}

/// How many percent of the five hours went while a question was answered, for all of the user's work with Claude
pub fn share_of_plan(question: &Question, entries: &[Entry]) -> Option<f64> {
    let end = question.at + question.seconds;
    let plans = entries.iter().filter_map(|entry| match entry {
        Entry::Plan(plan) => Some((plan.at, plan.five_hours?.percent)),
        _ => None,
    });
    let (_, before) =
        plans.clone().rfind(|(at, _)| (question.at.saturating_sub(300)..question.at + 30).contains(at))?;
    let (_, after) = plans.into_iter().find(|(at, _)| (end..end + 300).contains(at))?;
    // less than before: the five hours began again
    Some(if after >= before { after - before } else { after })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step(id: &str, inside: Option<&str>, read: u32, written: u32, content: Value) -> Value {
        let model = if inside.is_some() { "claude-sonnet-5-6" } else { "claude-opus-5-6" };
        let usage = json!({"input_tokens": 0, "cache_creation_input_tokens": written, "cache_read_input_tokens": read,
            "output_tokens": 1});
        json!({"type": "assistant", "parent_tool_use_id": inside,
            "message": {"id": id, "model": model, "usage": usage, "content": content}})
    }

    fn call(id: &str, tool: &str, input: Value) -> Value {
        json!({"type": "tool_use", "id": id, "name": format!("mcp__heartwood__{tool}"), "input": input})
    }

    fn result(id: &str, inside: Option<&str>, content: Value) -> Value {
        json!({"type": "user", "parent_tool_use_id": inside,
            "message": {"content": [{"type": "tool_result", "tool_use_id": id, "content": content}]}})
    }

    fn cost<'a>(used: &'a Used, tool: &str, place: &str) -> &'a Part {
        used.parts.iter().find(|part| part.tool == tool && part.place == place).unwrap()
    }

    #[test]
    fn what_a_page_costs() {
        let mut meter = Meter::default();
        let page = json!({"url": "https://a.org/b", "part": 3});
        let answer =
            json!({"type": "stream_event", "event": {"type": "message_delta", "usage": {"output_tokens": 100}}});
        let lines = [
            step("1", None, 0, 1000, json!([{"type": "text", "text": "Well"}])),
            step("1", None, 0, 1000, json!([call("a", "open_page", page), call("b", "check_tree", json!({}))])),
            result("a", None, json!([{"type": "image"}, {"type": "image"}])),
            result("b", None, json!([{"type": "text", "text": "x".repeat(4000)}])),
            step("2", None, 1000, 4000, json!([call("c", "list_sources", json!({}))])),
            answer,
            result("c", None, json!("none")),
            step("3", None, 5000, 0, json!([])),
        ];
        let used = lines.iter().filter_map(|line| meter.hear(line)).last().unwrap();
        // 1000 when it is new, then twice as a part of what is read again
        assert_eq!(cost(&used, "", "").cost.tokens, 3000.0);
        // three quarters of the 4000 that came with the tree, again in the next step, and of the answer about both
        let page = cost(&used, "open_page", "https://a.org/b, page 3");
        assert_eq!((page.cost.tokens, page.times), (3000.0 + 3000.0 + 75.0, 1));
        let dollars = (3000.0 * WRITE + 3000.0 * READ_AGAIN + 75.0 * ANSWER) * 4.0 / 1e6;
        assert!((page.cost.dollars - dollars).abs() < 1e-9);
        assert_eq!(used.cost().tokens, 1000.0 + 5000.0 + 100.0 + 5000.0);
    }

    #[test]
    fn the_browser_counts_for_the_site() {
        let mut meter = Meter::default();
        let call = |id: &str, tool: &str, input: Value| json!({"type": "tool_use", "id": id, "name": format!("mcp__claude-in-chrome__{tool}"), "input": input});
        let calls = [call("a", "navigate", json!({"url": "a.org/b"})), call("b", "read_page", json!({"tabId": 1}))];
        let used = meter.hear(&step("1", None, 0, 10, json!(calls))).unwrap();
        assert_eq!(cost(&used, "mcp__claude-in-chrome__read_page", "https://a.org/b").times, 1);
    }

    #[test]
    fn a_searcher_counts_for_itself() {
        let mut meter = Meter::default();
        meter.hear(&step("1", None, 0, 1000, json!([{"type": "tool_use", "id": "s", "name": "Agent", "input": {}}])));
        meter.hear(&step("2", Some("s"), 0, 500, json!([call("a", "open_page", json!({"url": "https://a.org"}))])));
        meter.hear(&result("a", Some("s"), json!("x".repeat(2000)))); // some 500 tokens, for the report
        meter.hear(&result("s", None, json!("found")));
        meter.hear(&step("4", None, 1000, 10, json!([])));
        let models = json!({
            "claude-opus-5-6": {"inputTokens": 4020, "costUSD": 0.5},
            "claude-sonnet-5-6": {"inputTokens": 3000, "costUSD": 0.1},
            "claude-haiku-5-5": {"inputTokens": 7, "costUSD": 0.01}});
        let mut used = meter.hear(&json!({"type": "result", "modelUsage": models})).unwrap();
        let page = cost(&used, "open_page", "https://a.org");
        assert_eq!((page.cost.tokens, &*page.model), (500.0, "claude-sonnet-5-6"));

        // the end brings what was not seen
        used.settle(&Totals::new());
        assert_eq!(cost(&used, "open_page", "https://a.org").cost.tokens, 1000.0);
        assert!((used.cost().dollars - 0.61).abs() < 1e-9 && (used.cost().tokens - 7027.0).abs() < 1e-6);
    }

    #[test]
    fn earlier_questions_are_not_counted_again() {
        let model = "claude-opus-5-6".to_string();
        let cost = |dollars: f64| Cost { tokens: dollars * 1000.0, dollars };
        let settled = |total: f64, before: f64| {
            let parts = vec![Part { model: model.clone(), cost: cost(1.0), ..Default::default() }];
            let mut used = Used { parts, totals: [(model.clone(), cost(total))].into() };
            used.settle(&[(model.clone(), cost(before))].into());
            used.cost().dollars
        };
        assert_eq!(settled(6.25, 5.0), 1.25);
        assert_eq!(settled(1.25, 5.0), 1.25, "older versions count only the last question");
        assert_eq!(settled(1.25, 0.5), 1.25);
    }

    #[test]
    fn keeps_and_compares() {
        let dir = tempfile::tempdir().unwrap();
        let plan = |at, percent| Plan { at, five_hours: Some(Limit { percent, resets: None }), week: None };
        let question = Question { at: 1000, seconds: 60, ..Default::default() };
        let entries = [
            Entry::Plan(plan(990, 10.0)),
            Entry::Plan(plan(1030, 11.0)),
            Entry::Question(question.clone()),
            Entry::Plan(plan(1062, 12.5)),
        ];
        entries.iter().for_each(|entry| add(dir.path(), entry));
        assert_eq!(read(dir.path()), entries);
        assert_eq!(share_of_plan(&question, &entries), Some(2.5));
        assert_eq!(share_of_plan(&question, &entries[..3]), None);
        clear(dir.path()).unwrap();
        assert!(read(dir.path()).is_empty());
    }
}
