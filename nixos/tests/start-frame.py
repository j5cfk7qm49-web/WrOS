"""Pixel checks shared by the Plymouth VM tests."""

INKS = ((0x4A, 0x76, 0xF8), (0x4A, 0xF8, 0x63), (0xF8, 0xBA, 0x4A), (0xF8, 0x4A, 0x84))
GROUND = (0x12, 0x12, 0x16)
TRACK = (0x34, 0x34, 0x3D)
TEXT = (0xDE, 0xDC, 0xD4)


def ppm_rgb(ppm):
    magic, size, maximum, pixels = ppm.split(b"\n", 3)
    width, height = map(int, size.split())
    assert magic == b"P6" and maximum == b"255" and len(pixels) == width * height * 3
    return width, height, pixels


def near_colour(pixel, colour):
    return all(abs(value - wanted) <= 8 for value, wanted in zip(pixel, colour))


def start_mark(ppm):
    width, height, pixels = ppm_rgb(ppm)
    x, y = width // 2 - 96, height // 2 - 104

    def rgb(col, row):
        offset = 3 * (row * width + col)
        return pixels[offset:offset + 3]

    tiles, bars = [], []
    for i, ink in enumerate(INKS):
        left = x + 48 * i
        edge = rgb(left + 4, y + 4)
        inside = rgb(left + 7, y + 7)
        muted = tuple(round(0.52 * value + 0.48 * bg) for value, bg in zip(ink, GROUND))
        if near_colour(inside, ink) and near_colour(edge, (0, 0, 0)):
            tiles.append("filled")
        elif near_colour(inside, GROUND) and near_colour(edge, ink):
            tiles.append("active")
        elif near_colour(inside, GROUND) and near_colour(edge, muted):
            tiles.append("muted")
        else:
            tiles.append("other")
        line = [rgb(left + 6 + col, y + 58) for col in range(36)]
        if all(near_colour(pixel, ink) or near_colour(pixel, TRACK) for pixel in line):
            bars.append(tuple(col for col, pixel in enumerate(line) if near_colour(pixel, ink)))
        else:
            bars.append(None)

    caption = sum(
        near_colour(rgb(col, row), TEXT)
        for row in range(height // 2 - 22, height // 2 + 12)
        for col in range(width // 2 - 160, width // 2 + 160)
    )
    return tiles, bars, caption


def is_start_step(frame, done, *, waiting=False):
    tiles, bars, caption = frame
    if done < 4:
        expected = ["filled"] * done + ["active"] + ["muted"] * (3 - done)
    else:
        expected = ["filled"] * 4
    if tiles != expected or caption < 20:
        return False
    if bars[:done] != [tuple(range(36))] * done:
        return False
    if waiting or done == 4:
        return bars[done:] == [()] * (4 - done)
    block = bars[done]
    return (block is not None and len(block) == 11
            and block == tuple(range(block[0], block[0] + 11))
            and bars[done + 1:] == [()] * (3 - done))


def sign_in_mark(ppm):
    width, height, pixels = ppm_rgb(ppm)
    # Each of the four colours must occupy the header. The console's green
    # text and the account/password form cannot satisfy this.
    counts = [0] * len(INKS)
    for y in range(0, height // 3, 2):
        for x in range(0, width, 2):
            offset = 3 * (y * width + x)
            pixel = pixels[offset:offset + 3]
            for i, ink in enumerate(INKS):
                counts[i] += near_colour(pixel, ink)
    return counts
