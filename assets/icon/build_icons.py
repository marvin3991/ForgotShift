"""從 Marvin 提供的向量圖做出 ForgotShift 的圖示檔。

用法（在 repo 根目錄）：

    python assets/icon/build_icons.py                      # 產生兩個 .ico
    python assets/icon/build_icons.py --preview 路徑.png   # 另外畫一張各尺寸的對照圖

需要 Pillow 和 NumPy（2026-12-28 用的是 Pillow 13.0.0、NumPy 2.5.3）。不需要其他繪圖程式：
`forgotshift.svg` 只有兩個圓角方塊、一個由直線組成的箭頭和三組線性漸層，這個程式自己讀、自己畫。
向量圖裡出現這裡不認得的東西時會直接停下，不會畫出不完整的圖。

做法：

- 40 像素以上：照向量圖畫。
- 32 像素以下：照向量圖的構圖重畫簡化版。照比例縮到 16 像素時，框線只有 0.3 像素、空心箭頭的線條不到 1 像素，
  深色工作列上幾乎看不見。重畫的版本每個尺寸各自決定像素位置，框線和箭頭的直線都落在整數像素上，
  箭頭改成實心、斜邊改成 45 度。顏色仍然取自向量圖的三組漸層。
- 暫停狀態：框線依亮度換成灰階，箭頭換成暫停符號（暫停時圖示要明顯不同）。
"""

import argparse
import io
import re
import struct
import xml.etree.ElementTree as ElementTree
from pathlib import Path

import numpy as np
from PIL import Image, ImageDraw

HERE = Path(__file__).resolve().parent
SOURCE = HERE / "forgotshift.svg"

# 圖示檔要包含的尺寸。
SIZES = [16, 20, 24, 32, 40, 48, 64, 256]
# 算邊緣的平滑程度時，整張圖在每個方向大約取幾個點。256 像素的圖每個像素取 8×8 點，
# 越小的圖每個像素分到越多點（64 像素是 32×32 點），小圖的邊緣因此算得更準。
SAMPLE_GRID = 2048

# ---- 向量圖裡各部分的名稱（元素的 id）----
SVG = "{http://www.w3.org/2000/svg}"
FRAME, BACKGROUND, ARROW = "frame", "background", "arrow"
# 這個程式看得懂的屬性。出現其他屬性（例如變形、透明度、外框線）就停下，不會默默略過。
KNOWN_ATTRIBUTES = {
    "svg": {"width", "height", "viewBox"},
    "title": set(),
    "defs": set(),
    "linearGradient": {"id", "gradientUnits", "x1", "y1", "x2", "y2"},
    "stop": {"offset", "stop-color"},
    "rect": {"id", "x", "y", "width", "height", "rx", "fill"},
    "path": {"id", "fill", "fill-rule", "d"},
}

# ---- 暫停狀態的顏色 ----
# 底色、框線最亮處的灰、暫停符號。框線其餘的地方依原本的亮度落在底色和最亮的灰之間。
PAUSED_FILL = (0x24, 0x2B, 0x31)
PAUSED_BRIGHT = (0xC4, 0xCD, 0xD3)
PAUSED_GLYPH = (0xD5, 0xDC, 0xE0)
# ITU-R BT.709 的亮度係數。
LUMA = np.array([0.2126, 0.7152, 0.0722])

# ---- 40 像素以上的暫停符號，佔圖示邊長的比例 ----
# 每條直線的寬度、兩條之間空隙的一半、上緣、下緣。實際位置會取到整數像素。
PAUSE_BAR_WIDTH = 1 / 8
PAUSE_HALF_GAP = 1 / 16
PAUSE_TOP = 0.28
PAUSE_BOTTOM = 0.72

# ---- 重畫的簡化版：每個尺寸各自決定的像素值 ----
# 邊長: (框線粗細, 圓角半徑, 箭頭尖端的 y, 箭頭半寬, 箭桿半寬, 箭桿底的 y)。
# 箭頭的斜邊是 45 度，所以箭頭的高度等於半寬。向量圖的比例是：圓角半徑為邊長的 0.13、
# 箭頭尖端在 0.17、半寬 0.36、箭桿半寬 0.16、箭桿底在 0.81；這裡取接近的整數像素，並讓箭頭四周至少留 2 像素。
REDRAWN_ARROW = {
    16: (1, 2, 3, 5, 2, 13),
    20: (1, 3, 3, 7, 3, 16),
    24: (2, 3, 4, 8, 4, 19),
    32: (2, 4, 5, 11, 5, 26),
}
# 邊長: (每條直線的寬度, 兩條之間空隙的一半, 上緣的 y, 下緣的 y)。
REDRAWN_PAUSE = {
    16: (2, 1, 4, 12),
    20: (3, 1, 6, 14),
    24: (3, 2, 7, 17),
    32: (4, 2, 9, 23),
}

# ---- 對照圖 ----
# Windows 11 工作列在淺色與深色模式下的底色（預設佈景主題、關閉透明效果時）。
TASKBAR_LIGHT = (0xF3, 0xF3, 0xF3)
TASKBAR_DARK = (0x20, 0x20, 0x20)
PREVIEW_ZOOM = 8
PREVIEW_PADDING = 12
PREVIEW_LARGEST = 64


class Gradient:
    """向量圖裡的一組線性漸層。"""

    def __init__(self, element):
        if element.get("gradientUnits") != "userSpaceOnUse":
            raise ValueError(f"漸層 {element.get('id')} 的座標要用向量圖自己的單位")
        self.start = np.array([float(element.get("x1")), float(element.get("y1"))])
        self.end = np.array([float(element.get("x2")), float(element.get("y2"))])
        stops = [(float(stop.get("offset", "0")), colour(stop.get("stop-color"))) for stop in element.iter(SVG + "stop")]
        self.offsets = np.array([offset for offset, _ in stops])
        self.colours = np.array([rgb for _, rgb in stops], dtype=float)
        if len(stops) < 2 or np.any(np.diff(self.offsets) <= 0) or np.array_equal(self.start, self.end):
            raise ValueError(f"漸層 {element.get('id')} 要有兩個以上、位置遞增的顏色，起點和終點不能相同")

    def at(self, xs, ys):
        """各點的顏色。座標是向量圖的單位。超出兩端的地方沿用兩端的顏色。"""
        along = self.end - self.start
        t = ((xs - self.start[0]) * along[0] + (ys - self.start[1]) * along[1]) / (along @ along)
        return np.stack([np.interp(t, self.offsets, self.colours[:, channel]) for channel in range(3)], axis=-1)

    def brightest(self):
        return float((self.colours @ LUMA).max())

    def darkest(self):
        return float((self.colours @ LUMA).min())


class Artwork:
    """讀進來的向量圖：三個形狀和各自的漸層。"""

    def __init__(self, path):
        root = ElementTree.parse(path).getroot()
        for element in root.iter():
            check_known(element)
        left, top, width, height = (float(value) for value in root.get("viewBox").split())
        if (left, top) != (0, 0) or width != height:
            raise ValueError("向量圖的畫面要是從 0 開始的正方形")
        # 向量圖的邊長（它自己的單位）。
        self.side = width
        self.gradients = {element.get("id"): Gradient(element) for element in root.iter(SVG + "linearGradient")}
        drawn = [element for element in root if element.tag not in (SVG + "title", SVG + "defs")]
        if [element.get("id") for element in drawn] != [FRAME, BACKGROUND, ARROW]:
            raise ValueError("向量圖要依序有外框、底色、箭頭三個元素")
        frame, background, arrow = drawn
        self.frame, self.rim = rounded_box(frame), self.fill_of(frame)
        self.background, self.navy = rounded_box(background), self.fill_of(background)
        self.arrow, self.spectrum = outline(arrow), self.fill_of(arrow)

    def fill_of(self, element):
        match = re.fullmatch(r"url\(#(.+)\)", element.get("fill", ""))
        if not match or match.group(1) not in self.gradients:
            raise ValueError(f"{element.get('id')} 的顏色要是向量圖裡定義的一組漸層")
        return self.gradients[match.group(1)]


def check_known(element):
    """元素和它的屬性都要是這個程式看得懂的。"""
    name = element.tag.removeprefix(SVG)
    if name not in KNOWN_ATTRIBUTES:
        raise ValueError(f"向量圖裡有這個程式不處理的元素：{name}")
    unknown = set(element.keys()) - KNOWN_ATTRIBUTES[name]
    if unknown:
        raise ValueError(f"{name} 有這個程式不處理的屬性：{'、'.join(sorted(unknown))}")


def colour(text):
    if not re.fullmatch(r"#[0-9A-Fa-f]{6}", text):
        raise ValueError(f"看不懂的顏色：{text}")
    return tuple(int(text[index : index + 2], 16) for index in (1, 3, 5))


def rounded_box(element):
    """向量圖的圓角方塊，回傳「點是否在裡面」的函式。"""
    if element.tag != SVG + "rect":
        raise ValueError(f"{element.get('id')} 要是圓角方塊")
    left, top = float(element.get("x", "0")), float(element.get("y", "0"))
    right, bottom = left + float(element.get("width")), top + float(element.get("height"))
    radius = float(element.get("rx", "0"))
    return lambda xs, ys: in_rounded_box(xs, ys, left, top, right, bottom, radius)


def outline(element):
    """向量圖的箭頭：只有直線的封閉外框，重疊的部分挖空。回傳「點是否在裡面」的函式。"""
    if element.tag != SVG + "path" or element.get("fill-rule") != "evenodd":
        raise ValueError(f"{element.get('id')} 要是重疊處挖空的路徑")
    tokens = re.findall(r"[A-Za-z]|-?\d*\.?\d+", element.get("d"))
    loops, x, y, index = [], 0.0, 0.0, 0
    while index < len(tokens):
        command = tokens[index]
        index += 1
        if command == "M" or command == "L":
            x, y = float(tokens[index]), float(tokens[index + 1])
            index += 2
            if command == "M":
                loops.append([])
        elif command == "H":
            x = float(tokens[index])
            index += 1
        elif command == "V":
            y = float(tokens[index])
            index += 1
        elif command == "Z":
            continue
        else:
            raise ValueError(f"路徑裡有這個程式不處理的指令：{command}")
        loops[-1].append((x, y))

    def inside(xs, ys):
        result = np.zeros(xs.shape, dtype=bool)
        for loop in loops:
            result ^= in_polygon(xs, ys, loop)
        return result

    return inside


def in_polygon(xs, ys, points):
    """點是否在多邊形裡：從這個點往右畫一條線，數它穿過幾條邊。"""
    inside = np.zeros(xs.shape, dtype=bool)
    for (x1, y1), (x2, y2) in zip(points, points[1:] + points[:1]):
        if y1 != y2:
            inside ^= ((y1 > ys) != (y2 > ys)) & (xs < x1 + (ys - y1) * (x2 - x1) / (y2 - y1))
    return inside


def in_rounded_box(xs, ys, left, top, right, bottom, radius):
    """點是否在圓角方塊裡：到「往內縮一個半徑的方塊」的距離不超過半徑。"""
    nearest_x = np.clip(xs, left + radius, right - radius)
    nearest_y = np.clip(ys, top + radius, bottom - radius)
    return (xs - nearest_x) ** 2 + (ys - nearest_y) ** 2 <= radius**2


def nearest_pixel(value):
    """四捨五入到整數像素（Python 內建的 round 遇到 .5 會取偶數，這裡一律進位）。"""
    return int(value + 0.5)


def draw(art, size, paused):
    """畫出邊長 size 像素的圖示。"""
    per_side = SAMPLE_GRID // size
    count = size * per_side
    centres = (np.arange(count) + 0.5) / per_side
    # 取樣點的位置，單位是像素；換成向量圖的單位用來查漸層的顏色。
    xs, ys = np.meshgrid(centres, centres)
    art_xs, art_ys = xs * art.side / size, ys * art.side / size
    across = np.abs(xs - size // 2)

    if size in REDRAWN_ARROW:
        border, radius, apex, head, shaft, bottom = REDRAWN_ARROW[size]
        frame = in_rounded_box(xs, ys, 0, 0, size, size, radius)
        background = in_rounded_box(xs, ys, border, border, size - border, size - border, radius - border)
        base = apex + head
        arrow = ((ys >= apex) & (ys < base) & (across < ys - apex)) | ((ys >= base) & (ys < bottom) & (across < shaft))
        bar, half_gap, top, low = REDRAWN_PAUSE[size]
    else:
        frame, background, arrow = art.frame(art_xs, art_ys), art.background(art_xs, art_ys), art.arrow(art_xs, art_ys)
        bar, half_gap = nearest_pixel(size * PAUSE_BAR_WIDTH), nearest_pixel(size * PAUSE_HALF_GAP)
        top, low = nearest_pixel(size * PAUSE_TOP), nearest_pixel(size * PAUSE_BOTTOM)

    rim = art.rim.at(art_xs, art_ys)
    if paused:
        # 框線依亮度換成灰階：向量圖底色的亮度對到暫停的底色，框線最亮處對到最亮的灰。
        dark, bright = art.navy.darkest(), art.rim.brightest()
        t = np.clip((rim @ LUMA - dark) / (bright - dark), 0, 1)[..., None]
        rim = np.array(PAUSED_FILL) * (1 - t) + np.array(PAUSED_BRIGHT) * t
        bars = (across >= half_gap) & (across < half_gap + bar) & (ys >= top) & (ys < low)
        layers = [(frame, rim), (background, np.array(PAUSED_FILL, dtype=float)), (bars, np.array(PAUSED_GLYPH, dtype=float))]
    else:
        layers = [(frame, rim), (background, art.navy.at(art_xs, art_ys)), (arrow, art.spectrum.at(art_xs, art_ys))]

    # 每個取樣點不是透明就是某一層的顏色；後面的層蓋掉前面的。
    rgb = np.zeros((count, count, 3))
    covered = np.zeros((count, count), dtype=bool)
    for inside, colours in layers:
        rgb[inside] = colours[inside] if colours.ndim == 3 else colours
        covered |= inside

    def per_pixel(values):
        shape = (size, per_side, size, per_side) + values.shape[2:]
        return values.reshape(shape).mean(axis=(1, 3))

    # 一個像素的顏色是它裡面有顏色的取樣點的平均，不透明度是有顏色的取樣點所佔的比例。
    alpha = per_pixel(covered.astype(float))
    rgb = per_pixel(rgb * covered[..., None]) / np.maximum(alpha, 1 / per_side**2)[..., None]
    pixels = np.dstack([rgb, alpha * 255]).round().astype(np.uint8)
    return Image.fromarray(pixels, "RGBA")


def dib(image):
    """.ico 裡的點陣圖格式：32 位元、由下到上，後面接一張 1 位元的遮罩。"""
    size = image.width
    pixels = np.array(image)[::-1, :, [2, 1, 0, 3]]
    # BITMAPINFOHEADER（40 個位元組）。高度是兩倍，因為把遮罩也算進去。
    header = struct.pack("<IiiHHIIiiII", 40, size, size * 2, 1, 32, 0, 0, 0, 0, 0, 0)
    # 遮罩每列補齊到 4 個位元組。完全透明的像素設成 1，舊程式才不會把它畫成黑色。
    row_bytes = ((size + 31) // 32) * 4
    transparent = np.array(image)[::-1, :, 3] == 0
    mask = b"".join(np.packbits(row).tobytes().ljust(row_bytes, b"\0") for row in transparent)
    return header + pixels.tobytes() + mask


def png(image):
    buffer = io.BytesIO()
    image.save(buffer, "PNG", optimize=True)
    return buffer.getvalue()


def write_ico(path, images):
    """256 像素用 PNG，其餘用點陣圖：這是 Windows 圖示檔慣用的組合，資源編譯器也讀得懂。"""
    blobs = [png(image) if image.width >= 256 else dib(image) for image in images]
    # 檔頭 6 個位元組，每張圖的目錄 16 個位元組。
    offset = 6 + 16 * len(images)
    out = [struct.pack("<HHH", 0, 1, len(images))]
    for image, blob in zip(images, blobs):
        # 邊長只有一個位元組，256 寫成 0。
        side = image.width % 256
        out.append(struct.pack("<BBBBHHII", side, side, 0, 0, 1, 32, len(blob), offset))
        offset += len(blob)
    path.write_bytes(b"".join(out + blobs))


def preview(path, sets):
    """每個尺寸各畫在淺色和深色工作列的底色上：原尺寸一張、放大一張。"""
    zoom, pad = PREVIEW_ZOOM, PREVIEW_PADDING
    shown = [size for size in SIZES if size <= PREVIEW_LARGEST]
    width = pad + sum(size * zoom + size + 2 * pad for size in shown)
    row_height = PREVIEW_LARGEST * zoom + 2 * pad
    backgrounds = [TASKBAR_LIGHT, TASKBAR_DARK]
    sheet = Image.new("RGB", (width, row_height * len(sets) * len(backgrounds)))
    y = 0
    for images in sets:
        for background in backgrounds:
            ImageDraw.Draw(sheet).rectangle((0, y, width, y + row_height - 1), fill=background)
            x = pad
            for image in images:
                if image.width > PREVIEW_LARGEST:
                    continue
                sheet.paste(image, (x, y + pad), image)
                x += image.width + pad
                enlarged = image.resize((image.width * zoom, image.width * zoom), Image.Resampling.NEAREST)
                sheet.paste(enlarged, (x, y + pad), enlarged)
                x += enlarged.width + pad
            y += row_height
    sheet.save(path)


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--preview", type=Path, help="另外把各尺寸畫成一張對照圖")
    args = parser.parse_args()

    art = Artwork(SOURCE)
    normal = [draw(art, size, False) for size in SIZES]
    paused = [draw(art, size, True) for size in SIZES]
    write_ico(HERE / "forgotshift.ico", normal)
    write_ico(HERE / "forgotshift-paused.ico", paused)
    if args.preview:
        preview(args.preview, [normal, paused])


if __name__ == "__main__":
    main()
