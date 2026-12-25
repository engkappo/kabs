"""Draw the Google Play icon and feature graphic (needs Pillow)."""
from pathlib import Path

from PIL import Image, ImageDraw, ImageFont

HERE = Path(__file__).parent
BACK, TEAL, ORANGE, WHITE = "#1B1B1F", "#25636C", "#F2A93B", "#FFFFFF"


def mark(draw, x, y, side):
    """The launcher icon (a box pressed between two bars) on a 108 unit grid."""
    def box(x0, y0, x1, y1, colour):
        unit = side / 108
        draw.rectangle([x + x0 * unit, y + y0 * unit, x + x1 * unit, y + y1 * unit], colour)

    box(32, 42, 76, 66, TEAL)
    box(28, 30, 80, 38, ORANGE)
    box(28, 70, 80, 78, ORANGE)
    box(51, 44, 57, 64, ORANGE)


def icon():
    # Play rounds the corners itself, so the square is filled to its edges.
    image = Image.new("RGBA", (2048, 2048), BACK)
    # The launcher shows the middle 72 of the 108 units.
    side = 2048 * 108 / 72
    mark(ImageDraw.Draw(image), (2048 - side) / 2, (2048 - side) / 2, side)
    image.resize((512, 512), Image.LANCZOS).save(HERE / "icon-512.png")


def feature():
    image = Image.new("RGB", (2048, 1000), BACK)
    draw = ImageDraw.Draw(image)
    mark(draw, -20, -40, 1080)
    bold = ImageFont.truetype("segoeuib.ttf", 260)
    plain = ImageFont.truetype("segoeui.ttf", 76)
    draw.text((900, 230), "Kabs", WHITE, font=bold)
    draw.text((912, 580), "Compress, extract, protect", "#C9D1D9", font=plain)
    image.resize((1024, 500), Image.LANCZOS).save(HERE / "feature-1024x500.png")


icon()
feature()
