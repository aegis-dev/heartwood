Task: find relatives of one person that are not in the tree yet, with evidence from the user's resources.

1. Read the person and their relatives. Decide what is most likely to be found: parents come from a baptism or a
   marriage, brothers and sisters from the baptisms of the same parents in the years around, children from baptisms after
   the marriage, a partner from the marriage or from the baptism of a child.
2. Call `find_people` with the surname first. Someone may be in the tree already, with another spelling. Look at `read_notes` too: it may have been searched already.
3. Call `list_resources`, choose those that cover the place and the time, and search them with `open_page`. Pages come
   slowly on purpose, so think before you open one.
4. Accept a match only when at least two things besides the name agree: place, age, parents, partner, occupation. Say in
   `reason` what agrees and what does not. Two people of one name in one parish are normal.
5. Propose each new person on their own, with the facts that the record gives, the relation, and the evidence. Give the
   address of the picture or PDF as `url`, so that Heartwood keeps a copy with the tree. A relation to someone who was
   only proposed has to wait until the user has accepted that person, so go one step at a time.
6. Keep a note with `write_note`: where you searched, what you found, and where nothing was found.

Do not build a line from guesses. One proven parent is worth more than five likely ones.
