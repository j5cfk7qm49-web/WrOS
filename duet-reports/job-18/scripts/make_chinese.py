#!/usr/bin/env python3
"""Makes the Chinese pages: public-domain words, set and then worn like a scan.

No real scan of a Chinese book could be reached from the machine this ran on, so these
pages stand in. They are kinder than real ones. Usage: make_chinese.py PAGES TRUTH
"""
import sys
from pathlib import Path

import numpy as np
from PIL import Image, ImageDraw, ImageFilter, ImageFont, features

PAGES, TRUTH = Path(sys.argv[1]), Path(sys.argv[2])
assert features.check("raqm"), "Pillow needs raqm for vertical text"
RNG = np.random.default_rng(38)

# Lu Xun, "Kong Yiji" (1919). He died in 1936.
KONG = [
    "鲁镇的酒店的格局，是和别处不同的：都是当街一个曲尺形的大柜台，柜里面预备着热水，可以随时温酒。做工的人，傍午傍晚散了工，每每花四文铜钱，买一碗酒，——这是二十多年前的事，现在每碗要涨到十文，——靠柜外站着，热热的喝了休息；倘肯多花一文，便可以买一碟盐煮笋，或者茴香豆，做下酒物了。",
    "我从十二岁起，便在镇口的咸亨酒店里当伙计，掌柜说，样子太傻，怕侍候不了长衫主顾，就在外面做点事罢。外面的短衣主顾，虽然容易说话，但唠唠叨叨缠夹不清的也很不少。他们往往要亲眼看着黄酒从坛子里舀出，看过壶子底里有水没有，又亲看将壶子放在热水里，然后放心：在这严重监督之下，羼水也很为难。",
    "孔乙己是站着喝酒而穿长衫的唯一的人。他身材很高大；青白脸色，皱纹间时常夹些伤痕；一部乱蓬蓬的花白的胡子。穿的虽然是长衫，可是又脏又破，似乎十多年没有补，也没有洗。他对人说话，总是满口之乎者也，教人半懂不懂的。",
]
# Tao Yuanming, "Peach Blossom Spring" (421).
PEACH = [
    "晉太元中，武陵人捕魚為業，緣溪行，忘路之遠近。忽逢桃花林，夾岸數百步，中無雜樹，芳草鮮美，落英繽紛。漁人甚異之。復前行，欲窮其林。",
    "林盡水源，便得一山。山有小口，彷彿若有光，便捨船，從口入。初極狹，纔通人；復行數十步，豁然開朗。土地平曠，屋舍儼然，有良田、美池、桑竹之屬。阡陌交通，雞犬相聞。其中往來種作，男女衣著，悉如外人；黃髮垂髫，並怡然自樂。",
    "見漁人，乃大驚，問所從來，具答之。便要還家，設酒、殺雞、作食。村中聞有此人，咸來問訊。自云先世避秦時亂，率妻子邑人來此絕境，不復出焉，遂與外人間隔。問今是何世，乃不知有漢，無論魏、晉。",
]
# The Analects, first chapter, with invented short notes in small type beside them.
ANALECTS = [
    ("學而時習之不亦說乎", "說與悅同學之為言效也"),
    ("有朋自遠方來不亦樂乎", "朋同類也自遠方來則近者可知"),
    ("人不知而不慍不亦君子乎", "慍含怒意君子成德之名"),
    ("其為人也孝弟而好犯上者鮮矣", "善事父母為孝善事兄長為弟"),
    ("君子務本本立而道生", "務專力也本猶根也"),
    ("巧言令色鮮矣仁", "巧好令善也"),
    ("吾日三省吾身", "盡己之謂忠以實之謂信"),
]
NOTO = "/usr/share/fonts/opentype/noto/NotoSerifCJK-Regular.ttc"
SC, TC = 2, 3
OLD_GB = "/usr/share/fonts/truetype/arphic-gbsn00lp/gbsn00lp.ttf"
UMING = "/usr/share/fonts/truetype/arphic/uming.ttc"
UKAI = "/usr/share/fonts/truetype/arphic/ukai.ttc"
W, H = 1748, 2480  # A5 at 300 dpi

NO_START = "，。、；：？！」』）"


def lines_of(text, n):
    """Break into lines of n signs, none beginning with a stop."""
    out = []
    while text:
        k = n
        while k < len(text) and text[k] in NO_START:
            k += 1
        out.append(text[:k])
        text = text[k:]
    return out


def horizontal(draw, paras, font, x, y, cols, step):
    size = font.size
    for p in paras:
        for line in lines_of("　　" + p, cols):
            draw.text((x, y), line, font=font, fill=0)
            y += int(size * step)
    return y


def vertical(draw, paras, font, right, top, rows, step):
    size = font.size
    x = right - size
    for p in paras:
        for line in lines_of("　" + p, rows):
            draw.text((x, top), line, font=font, fill=0, direction="ttb", language="zh-Hant")
            x -= int(size * step)
    return x


def worn(im, bad):
    """Ink, paper, light, dust and a crooked page, as a scanner sees them."""
    a = np.asarray(im.filter(ImageFilter.GaussianBlur(1.1 if bad else 0.7)), dtype=np.float32) / 255
    h, w = a.shape
    # Ink that isn't even.
    patch = RNG.normal(0, 1, (h // 24 + 1, w // 24 + 1)).astype(np.float32)
    patch = np.asarray(Image.fromarray(patch).resize((w, h), Image.BICUBIC))
    ink = (1 - a) * np.clip((0.86 if not bad else 0.66) + patch * (0.05 if not bad else 0.16), 0, 1)
    if bad:
        back = Image.fromarray((np.fliplr(ink) * 255).astype(np.uint8))
        back = np.asarray(back.filter(ImageFilter.GaussianBlur(3)), dtype=np.float32) / 255
        ink = np.maximum(ink, np.roll(back, (31, 17), (0, 1)) * 0.22)
    paper = 0.93 if not bad else 0.80
    light = np.linspace(1, 0.95 if not bad else 0.74, w, dtype=np.float32)[None, :]
    out = paper * light * (1 - ink) + RNG.normal(0, 0.015 if not bad else 0.045, (h, w))
    im = Image.fromarray((np.clip(out, 0, 1) * 255).astype(np.uint8))
    im = im.rotate(0.4 if not bad else -1.3, Image.BICUBIC, fillcolor=int(255 * paper * 0.9))
    return im


def keep(name, im, text, bad=False):
    im = worn(im, bad)
    path = PAGES / f"{name}.jpg"
    im.save(path, quality=45 if bad else 80, dpi=(300, 300))
    (TRUTH / f"{name}.txt").write_text(text.strip() + "\n")


def new():
    im = Image.new("L", (W, H), 255)
    return im, ImageDraw.Draw(im)


def main():
    for name, bad, face, index in [("zh-01-simp-clean", False, NOTO, SC), ("zh-02-simp-bad", True, OLD_GB, 0)]:
        im, d = new()
        f, small = ImageFont.truetype(face, 50, index=index), ImageFont.truetype(face, 34, index=index)
        d.text((W // 2 - 100, 130), "孔乙己", font=small, fill=0)
        horizontal(d, KONG, f, 200, 260, 26, 1.7)
        d.text((W // 2 - 20, H - 170), "21", font=small, fill=0)
        keep(name, im, "孔乙己\n" + "\n".join(KONG) + "\n21", bad)

    im, d = new()
    f, small = ImageFont.truetype(NOTO, 40, index=SC), ImageFont.truetype(NOTO, 28, index=SC)
    d.text((200, 130), "短篇小说选", font=small, fill=0)
    d.text((W - 250, 130), "22", font=small, fill=0)
    # Two columns: each line of the whole text in turn.
    rows = [l for p in KONG for l in lines_of("　　" + p, 15)]
    half = (len(rows) + 1) // 2
    for k, part in enumerate([rows[:half], rows[half:]]):
        y = 240
        for r in part:
            d.text((200 + k * 710, y), r, font=f, fill=0)
            y += 68
    d.line((200, H - 330, 700, H - 330), fill=0, width=2)
    note = "①本篇最初发表于一九一九年四月《新青年》第六卷第四号。"
    d.text((200, H - 310), note, font=small, fill=0)
    keep("zh-03-simp-columns", im, "短篇小说选 22\n" + "\n".join(KONG) + "\n" + note)

    im, d = new()
    f = ImageFont.truetype(UMING, 52, index=2)
    d.text((W // 2 - 130, 130), "桃花源記", font=f, fill=0)
    horizontal(d, PEACH, f, 200, 280, 25, 1.75)
    keep("zh-04-trad-clean", im, "桃花源記\n" + "\n".join(PEACH))

    for name, bad, face, index in [("zh-05-vert-clean", False, NOTO, TC), ("zh-06-vert-bad", True, UMING, 2)]:
        im, d = new()
        f, small = ImageFont.truetype(face, 54, index=index), ImageFont.truetype(face, 34, index=index)
        d.text((W - 260, 240), "桃花源記", font=f, fill=0, direction="ttb", language="zh-Hant")
        vertical(d, PEACH, f, W - 340, 240, 30, 1.8)
        keep(name, im, "桃花源記\n" + "\n".join(PEACH), bad)

    # Like a woodblock page: ruled columns, notes in two small columns under the words.
    im, d = new()
    f, small = ImageFont.truetype(UKAI, 92, index=2), ImageFont.truetype(UKAI, 46, index=2)
    d.rectangle((180, 200, W - 180, H - 200), outline=0, width=9)
    right, text = W - 190, []
    for k, (words, note) in enumerate(ANALECTS):
        x = right - 190 * (k + 1) + 48
        d.line((x - 48, 200, x - 48, H - 200), fill=0, width=3)
        d.text((x, 240), words, font=f, fill=0, direction="ttb", language="zh-Hant")
        y, half = 250 + 92 * len(words) + 20, (len(note) + 1) // 2
        d.text((x + 48, y), note[:half], font=small, fill=0, direction="ttb", language="zh-Hant")
        d.text((x - 4, y), note[half:], font=small, fill=0, direction="ttb", language="zh-Hant")
        text += [words, note]
    keep("zh-07-vert-woodblock", im, "\n".join(text))

    im, d = new()
    f = ImageFont.truetype(NOTO, 46, index=SC)
    mixed = [
        "鲁迅（Lu Xun，1881—1936）的《孔乙己》写于1918年冬天，第一次印出来是在《新青年》（New Youth）第6卷第4号。",
        "英文里有人译作 Kong Yiji，也有人写成 K'ung I-chi。书名不译，因为那是一个人的绰号。",
    ]
    y = 260
    for p in mixed:
        line = "　　"
        for ch in p:
            if d.textlength(line + ch, font=f) > W - 400 and ch not in NO_START:
                d.text((200, y), line, font=f, fill=0)
                line, y = "", y + 80
            line += ch
        d.text((200, y), line, font=f, fill=0)
        y += 80
    keep("zh-08-simp-latin", im, "\n".join(mixed))


main()
