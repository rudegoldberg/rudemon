# Draws the tray icons, one per whole °C: python3 gnome/make-tray-icons.py gnome/tray
# rudemon-temp-0 … rudemon-temp-99 (100 °C and up show as 99) and rudemon-temp-none ("--").
# White up to 55 °C, then yellow → orange → red, full red from 85 °C.
import os
import sys

DIGITS = {
    '0': [".####.", "##..##", "##..##", "##..##", "##..##", "##..##", "##..##", "##..##", "##..##", ".####."],
    '1': ["..##..", ".###..", "####..", "..##..", "..##..", "..##..", "..##..", "..##..", "..##..", "######"],
    '2': [".####.", "##..##", "....##", "....##", "...##.", "..##..", ".##...", "##....", "##....", "######"],
    '3': [".####.", "##..##", "....##", "....##", "..###.", "....##", "....##", "....##", "##..##", ".####."],
    '4': ["....##", "...###", "..####", ".##.##", "##..##", "######", "....##", "....##", "....##", "....##"],
    '5': ["######", "##....", "##....", "#####.", "....##", "....##", "....##", "....##", "##..##", ".####."],
    '6': [".####.", "##..##", "##....", "##....", "#####.", "##..##", "##..##", "##..##", "##..##", ".####."],
    '7': ["######", "....##", "....##", "...##.", "...##.", "..##..", "..##..", "..##..", "..##..", "..##.."],
    '8': [".####.", "##..##", "##..##", "##..##", ".####.", "##..##", "##..##", "##..##", "##..##", ".####."],
    '9': [".####.", "##..##", "##..##", "##..##", "##..##", ".#####", "....##", "....##", "##..##", ".####."],
    '-': ["......", "......", "......", "......", "######", "######", "......", "......", "......", "......"],
}
TOP = 3  # digits are 10 rows tall, centred in 16

STOPS = [(55, (255, 255, 255)), (56, (255, 216, 74)), (70, (255, 154, 46)), (85, (255, 59, 48))]


def colour(t):
    if t is None or t <= STOPS[0][0]:
        return '#ffffff'
    for (t0, c0), (t1, c1) in zip(STOPS, STOPS[1:]):
        if t <= t1:
            f = (t - t0) / (t1 - t0)
            return '#%02x%02x%02x' % tuple(round(a + (b - a) * f) for a, b in zip(c0, c1))
    return '#%02x%02x%02x' % STOPS[-1][1]


def svg(text, fill):
    glyphs = [DIGITS[ch] for ch in text]
    width = sum(len(g[0]) for g in glyphs) + len(glyphs) - 1
    x = (16 - width) // 2
    rects = []
    for g in glyphs:
        for dy, row in enumerate(g):
            for dx, c in enumerate(row):
                if c == '#':
                    rects.append(f'<rect x="{x + dx}" y="{TOP + dy}" width="1" height="1"/>')
        x += len(g[0]) + 1
    return ('<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" width="16" height="16" '
            f'shape-rendering="crispEdges"><g fill="{fill}">' + ''.join(rects) + '</g></svg>\n')


out = sys.argv[1]
os.makedirs(out, exist_ok=True)
for t in range(100):
    with open(os.path.join(out, f'rudemon-temp-{t}.svg'), 'w') as f:
        f.write(svg(str(t), colour(t)))
with open(os.path.join(out, 'rudemon-temp-none.svg'), 'w') as f:
    f.write(svg('--', colour(None)))
