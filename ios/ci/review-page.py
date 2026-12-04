"""review-page.py <dir>: writes <dir>/index.html, a dark page of the phone's screenshots: every screen in order, the
heading candidates side by side, then light appearance, larger text and the launch."""
import html
import sys
from pathlib import Path

ROUTES = ["home", "albums", "artists", "songs", "liked", "playlist", "album", "nowplaying", "queue", "search",
          "settings"]
NAMES = {
    "home": "Home", "albums": "Library: albums", "artists": "Library: artists", "songs": "Library: songs",
    "liked": "Library: liked", "playlist": "A playlist", "album": "An album", "nowplaying": "Now playing",
    "queue": "Queue", "search": "Search", "settings": "Settings",
}
FACES = {"sf": "SF Pro Condensed", "barlow": "Barlow Semi Condensed", "ddin": "D-DIN"}

STYLE = """
body { background: #050506; color: #e9e9ec; font: 14px/1.5 -apple-system, "Segoe UI", sans-serif; margin: 32px; }
h1 { font-size: 15px; letter-spacing: .24em; text-transform: uppercase; margin: 0 0 4px; }
h2 { font-size: 12px; letter-spacing: .24em; text-transform: uppercase; color: #c9c9cf; margin: 40px 0 14px;
     border-bottom: 1px solid rgba(255,255,255,.12); padding-bottom: 8px; }
p.lead { color: #8e8e96; margin: 0 0 8px; }
.row { display: flex; flex-wrap: wrap; gap: 22px; }
figure { margin: 0; width: 250px; }
img { width: 250px; border: 1px solid rgba(255,255,255,.07); display: block; }
figcaption { font: 12px/1.4 Consolas, "Cascadia Mono", monospace; color: #8e8e96; margin-top: 6px; }
"""


def figure(folder, name, caption):
    if not (folder / name).exists():
        return ""
    return (f'<figure><img src="{html.escape(name)}" alt="{html.escape(caption)}">'
            f"<figcaption>{html.escape(caption)}</figcaption></figure>")


def page(folder):
    parts = [f"<!DOCTYPE html><html lang=\"en\"><head><meta charset=\"utf-8\"><title>String for iPhone: screens</title>"
             f"<style>{STYLE}</style></head><body>",
             "<h1>String for iPhone</h1><p class=\"lead\">Simulator screenshots on made-up music. Buttons are still "
             "mockups.</p>"]
    screens = "".join(figure(folder, f"dark-{r}.png", NAMES[r]) for r in ROUTES)
    if screens:
        parts.append(f"<h2>Every screen</h2><div class=\"row\">{screens}</div>")
    for route in ["home", "album", "nowplaying"]:
        faces = "".join(figure(folder, f"font-{face}-{route}.png", label) for face, label in FACES.items())
        if faces:
            parts.append(f"<h2>Heading faces: {html.escape(NAMES[route])}</h2><div class=\"row\">{faces}</div>")
    if (folder / "fonts.png").exists():
        parts.append(f"<h2>The faces in one place</h2><div class=\"row\">{figure(folder, 'fonts.png', 'Fonts')}</div>")
    extra = "".join([
        figure(folder, "light-home.png", "Home, phone in light mode"),
        figure(folder, "light-nowplaying.png", "Now playing, phone in light mode"),
        figure(folder, "dark-home-xxxl.png", "Home, largest text size"),
        figure(folder, "light-launch.png", "The moment it opens"),
    ])
    if extra:
        parts.append(f"<h2>Light mode, larger text, launch</h2><div class=\"row\">{extra}</div>")
    parts.append("</body></html>")
    return "\n".join(parts)


if __name__ == "__main__":
    folder = Path(sys.argv[1])
    (folder / "index.html").write_text(page(folder), encoding="utf-8", newline="\n")
    print(folder / "index.html")
