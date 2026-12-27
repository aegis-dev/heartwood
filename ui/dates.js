// GEDCOM dates (5.5.1 and 7.0) for people to read. Pure functions.
// Year in our calendar, negative for BC. Hebrew and French years are converted roughly.
export function yearOf(date) {
    if (!date)
        return null;
    const text = date.replace(/\([^)]*\)?/g, ' '); // a phrase, not a date
    const m = /(?:^|[\s@])(\d{1,4})(?:\/\d{2,4})?\s*(B\.?\s?C\.?(?:\s?E\.?)?)?(?=\s*$|\s+(?:AND|TO|B\.?C)\b)/i.exec(text);
    const year = m ? Number(m[1]) : Number(/\b(\d{4})\b/.exec(text)?.[1] ?? NaN);
    if (Number.isNaN(year))
        return null;
    if (m?.[2])
        return -year;
    const calendar = /@#D([A-Z ]+)@|\b(HEBREW|FRENCH_R)\b/.exec(text.slice(0, (m?.index ?? 0) + 1) || text);
    const name = calendar?.[1] ?? calendar?.[2] ?? '';
    if (name === 'HEBREW')
        return year - 3761;
    if (name.startsWith('FRENCH'))
        return year + 1791;
    return year;
}
export const yearText = (y) => (y < 0 ? `${-y} BC` : String(y));
// "ABT 1902" -> "c. 1902"
export function shortYear(date) {
    const y = yearOf(date);
    if (y === null)
        return '';
    return /\b(ABT|EST|CAL|INT|BET|FROM|TO|BEF|AFT|HEBREW|FRENCH[ _]R)\b/i.test(date) ? `c. ${yearText(y)}` : yearText(y);
}
const WORDS = {
    ABT: 'about', EST: 'about', CAL: 'about', INT: '', BET: 'between', AND: 'and', FROM: 'from', TO: 'to',
    BEF: 'before', AFT: 'after', BCE: 'BC', BC: 'BC', GREGORIAN: '', UNKNOWN: '',
    // Hebrew months
    TSH: 'Tishrei', CSH: 'Marcheshvan', KSL: 'Kislev', TVT: 'Tevet', SHV: 'Shevat', ADR: 'Adar I', ADS: 'Adar',
    NSN: 'Nisan', IYR: 'Iyar', SVN: 'Sivan', TMZ: 'Tammuz', AAV: 'Av', ELL: 'Elul',
    // French Republican months
    VEND: 'Vendémiaire', BRUM: 'Brumaire', FRIM: 'Frimaire', NIVO: 'Nivôse', PLUV: 'Pluviôse', VENT: 'Ventôse',
    GERM: 'Germinal', FLOR: 'Floréal', PRAI: 'Prairial', MESS: 'Messidor', THER: 'Thermidor', FRUC: 'Fructidor',
    COMP: 'jour complémentaire',
};
// "BET 24 JUN 1958 AND ..." -> "between 24 Jun 1958 and ..."
export function readableDate(date) {
    const [, coded, phrase] = /^([^(]*)(.*)$/s.exec(date); // leave a phrase in brackets alone
    const calendars = [];
    const text = coded
        .replace(/@#D([A-Z ]+)@|\b(JULIAN|HEBREW|FRENCH_R)\b/g, (_, old, now) => {
        const name = old ?? now;
        if (name === 'JULIAN')
            calendars.push('Julian calendar');
        if (name === 'HEBREW')
            calendars.push('Hebrew calendar');
        if (name.startsWith('FRENCH'))
            calendars.push('French Republican calendar');
        return '';
    })
        .replace(/\b[A-Z]{2,9}\b/g, (w) => WORDS[w] ?? w[0] + w.slice(1).toLowerCase());
    const suffix = calendars.length ? `(${[...new Set(calendars)].join(', ')})` : '';
    return [text, suffix, phrase].join(' ').replace(/\s+/g, ' ').trim();
}
