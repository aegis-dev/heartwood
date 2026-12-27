// Small helpers for animating the tree. Pure functions.
export const ease = (t) => (t < 0.5 ? 4 * t ** 3 : 1 - (2 - 2 * t) ** 3 / 2);
export const mix = (a, b, t) => a + (b - a) * t;
const NUMBER = /-?\d+(?:\.\d+)?(?:e-?\d+)?/g;
// In-between shapes of two SVG paths, or null if they are not drawn with the same commands.
// Cards move in straight lines too, so connectors stay attached to them all the way.
export function pathMixer(from, to) {
    if (from.replace(NUMBER, '#') !== to.replace(NUMBER, '#'))
        return null;
    const a = (from.match(NUMBER) ?? []).map(Number);
    const b = (to.match(NUMBER) ?? []).map(Number);
    return (t) => {
        let i = 0;
        return to.replace(NUMBER, () => {
            const v = mix(a[i], b[i], t);
            i++;
            return String(Math.round(v * 100) / 100);
        });
    };
}
