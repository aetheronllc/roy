"""Pictures for the page in the Microsoft Store, in three languages, 1920x1080.

npm run dev &
python3 store/shots.py OUT      (needs playwright with chromium)
"""
import re
import sys
from pathlib import Path

from playwright.sync_api import sync_playwright

out = Path(sys.argv[1])
words = {
    "en": {"Blender Studio, открытые фильмы": "Blender Studio, open films", "Загрузки": "Downloads", "Кино": "Films", "Wikipedia, русский раздел, полный архив": "Wikipedia, English, without pictures"},
    "ru": {},
    "uz": {"Blender Studio, открытые фильмы": "Blender Studio, ochiq filmlar", "Загрузки": "Yuklamalar", "Кино": "Filmlar", "Wikipedia, русский раздел, полный архив": "Vikipediya, oʻzbekcha boʻlim, toʻliq arxiv"},
}
same = {
    r"store: false": "store: true",
    r"AmneziaVPN": "wg0",
    r"error: .error sending request.": "error: null",
    r"checkedAt: null": "checkedAt: Date.now() / 1000 - 400",
}


def demo(lang):
    def handle(route):
        r = route.fetch()
        body = r.text()
        for a, b in words[lang].items():
            body = body.replace(a, b)
        for a, b in same.items():
            body, found = re.subn(a, b, body)
            assert found, a
        route.fulfill(response=r, body=body)
    return handle


def details(p):
    p.locator("[data-id]").nth(1).click()
    p.wait_for_timeout(900)


def network(p, down=0):
    p.locator(".tools .icon").nth(-1).click()
    p.wait_for_timeout(200)
    p.locator("dialog nav button").nth(2).click()
    p.wait_for_timeout(500)
    p.locator("dialog .content").evaluate("(e, y) => (e.scrollTop = y)", down)


def feeds(p):
    p.locator(".tools .icon").nth(-3).click()
    p.wait_for_timeout(300)
    p.locator("dialog section .name").first.click()


shots = [
    ("1-downloads", "theme=dark", details),
    ("2-choose-files", "theme=light&add=magnet:?dn=Sintel", None),
    ("3-vpn", "theme=dark&route=vpn", network),
    ("4-phone", "theme=light&phone", lambda p: network(p, 900)),
    ("5-subscriptions", "theme=dark&feeds", feeds),
]
with sync_playwright() as pw:
    b = pw.chromium.launch()
    for lang in words:
        (out / lang).mkdir(parents=True, exist_ok=True)
        for name, query, then in shots:
            page = b.new_page(viewport={"width": 1440, "height": 810}, device_scale_factor=4 / 3)
            page.on("pageerror", lambda e: print(lang, name, e))
            page.route(re.compile(r"/src/lib/demo\.ts"), demo(lang))
            page.goto(f"http://localhost:5173/?lang={lang}&{query}")
            page.wait_for_timeout(2500)
            if then:
                then(page)
            page.wait_for_timeout(1200)
            page.screenshot(path=out / lang / f"{name}.png")
            page.close()
    b.close()
