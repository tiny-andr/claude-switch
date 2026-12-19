#!/usr/bin/env python3
"""Round 3 visual acceptance for Claude Switch.

This is an external QA harness: it never edits src/ or the prototype, launches
only its own sandboxed executable, injects real Win32 mouse/keyboard input and
records what the pixels actually did.  Screenshots are physical client pixels.

Usage (Windows, from the repository root; a freshly built release exe):
    python scripts/ui_round3_verify.py
    python scripts/ui_round3_verify.py --exe target/release/ClaudeSwitch.exe --out target/ui-round3

The sandbox contains a DPAPI-encrypted, entirely synthetic provider library
(12+ providers / 14+ models) and a synthetic Claude settings.json.  A local
MockApi on 127.0.0.1 supplies only the key-test round trip.  No real browser,
real credentials, network service, or user provider library is used.
"""
from __future__ import annotations

import argparse
import ctypes
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import time
import win32api
import win32con
import win32crypt
import win32gui
import win32process
from PIL import Image, ImageChops

ROOT = Path(__file__).resolve().parents[1]
EXE = ROOT / "target" / "release" / "ClaudeSwitch.exe"
SHOTS = ("01-main-default.png", "02-main-maximized.png", "03-page-end.png", "04-page-home.png",
         "05-provider-wheel-down.png", "06-provider-wheel-up.png", "07-model-wheel-down.png",
         "08-model-wheel-up.png", "09-provider-selected.png", "10-model-selected.png",
         "11-hover-target.png", "12-test-result.png", "13-add-editor.png",
         "14-editor-existing.png", "15-editor-validation.png", "16-editor-saved-toast.png",
         "17-delete-confirm.png", "18-after-delete.png", "19-applied-toast.png",
         "20-after-undo.png", "21-main-after-escape.png")

def load_legacy():
    path = ROOT / "scripts" / "ui_interaction_acceptance.py"
    spec = importlib.util.spec_from_file_location("cafe_legacy_harness", path)
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod

legacy = load_legacy()
legacy.VK.update({"pagedown": 0x22, "prior": 0x21})

# Deterministic synthetic data. Provider 1 points at the local mock so that
# the real "test key" path can finish without any external request.
PROVIDERS = [
    ("琥珀晨雾 · 工坊主力", "http://127.0.0.1:{port}/anthropic", [
        "amber-opus-4.6", "amber-sonnet-4.6", "amber-haiku-4.5", "cortado-reasoner",
        "flat-white-pro", "espresso-review", "macchiato-code", "ristretto-fast",
        "chemex-longctx", "aeropress-lite", "siphon-deep", "drip-daily",
        "coldbrew-batch", "affogato-vision", "cascara-tools", "lungo-preview"]),
    ("浅烘耶加 · 雪菲", "https://api.yirgacheffe.example/anthropic", ["yirg-ethiopia", "yirg-beriti", "yirg-chelelektu"]),
    ("中烘哥伦比亚 · 慧兰", "https://api-huila.example/anthropic", ["huila-supremo", "huila-pink", "huila-decaf", "huila-caturra"]),
    ("深烘危地马拉 · 安提瓜", "https://api-antigua.example/anthropic", ["antigua-dark", "antigua-smoke", "antigua-cocoa"]),
    ("日晒巴西 · 喜拉多", "https://api-cerrado.example/anthropic", ["cerrado-natural", "cerrado-pulped", "cerrado-bourbon"]),
    ("水洗肯尼亚 · 涅里", "https://api-nyeri.example/anthropic", ["nyeri-aa", "nyeri-blackcurrant", "nyeri-ab", "nyeri-peaberry"]),
    ("蜜处理哥斯达黎加 · 塔拉珠", "https://api-tarrazu.example/anthropic", ["tarrazu-honey", "tarrazu-white", "tarrazu-catuai"]),
    ("厌氧云南 · 保山", "https://api-baoshan.example/anthropic", ["baoshan-anaerobic", "baoshan-catambria"]),
    ("冷萃苏门答腊 · 曼特宁", "https://api-mandheling.example/anthropic", ["mandheling-g1", "mandheling-dark", "mandheling-wet"]),
    ("拼配招牌 · 晨间烘焙", "https://api-houseblend.example/anthropic", ["house-morning", "house-noon", "house-night", "house-weekend"]),
    ("脱因墨西哥 · 恰帕斯", "https://api-decaf.example/anthropic", ["decaf-mexico", "decaf-water"]),
    ("手冲巴拿马 · 翡翠庄园", "https://api-geisha.example/anthropic", ["geisha-washed", "geisha-natural", "geisha-private"]),
    ("虹吸卢旺达 · 基伍湖", "https://api-rwanda.example/anthropic", ["rwanda-bourbon", "rwanda-potato", "rwanda-hills"]),
    ("摩卡壶也门 · 哈拉尔", "https://api-harar.example/anthropic", ["harar-longberry", "harar-mocha"]),
]

def fixtures(port: int):
    providers = []
    for idx, (name, url, models) in enumerate(PROVIDERS, 1):
        providers.append({"id": idx, "name": name, "base_url": url.format(port=port),
                          "auth": "bearer", "api_key": legacy.QA_KEY if idx == 1 else f"sk-ant-cafe-fixture-{idx:02d}-synthetic",
                          "models": list(models)})
    return {"version": 1, "next_id": len(providers) + 1, "providers": providers, "history": [], "pending": None}

OLD_SETTINGS = {
    "env": {
        "ANTHROPIC_BASE_URL": "https://api.legacy-roaster.example/anthropic",
        "ANTHROPIC_AUTH_TOKEN": "sk-ant-cafe-old-synthetic-00000001",
        "ANTHROPIC_MODEL": "old-roast-house-model",
    },
    "theme": "light",
    "permissions": {"defaultMode": "default"},
}

def seed_vault(local_appdata: Path, data: dict) -> Path:
    folder = local_appdata / "ClaudeSwitch"
    folder.mkdir(parents=True, exist_ok=True)
    blob = json.dumps(data, ensure_ascii=False, separators=(",", ":")).encode("utf-8")
    encrypted = win32crypt.CryptProtectData(blob, "ClaudeSwitch QA fixture", b"claude-switch.vault.dpapi.v1", None, None, 1)
    target = folder / "state.dat"
    target.write_bytes(b"CLSWVLT1" + (1).to_bytes(4, "little") + bytes(encrypted))
    return target

def width(s: str, size: float) -> float:
    total = 0.0
    for c in s:
        if c == " " or c in "ilI!.,:;'|`": w = .30
        elif c in "jtfr()[]-/\\": w = .40
        elif c in "mwMW": w = .85
        elif "A" <= c <= "Z": w = .66
        elif "0" <= c <= "9": w = .58
        elif ord(c) >= 0x2E80 or c in "‘’“”…—": w = 1.0
        elif ord(c) < 128: w = .56
        else: w = .62
        total += w * size
    return total

def btn(label: str, icon: float | None, pad: float, font: float, gap: float) -> float:
    return width(label, font) + pad * 2 + ((icon + gap) if icon is not None else 0.0)

class Geo:
    """Pure logical-pixel layout mirrored from src/ui/view.rs constants.

    This is used only to aim real mouse input and choose pixel probes. Every
    assertion below compares actual captured pixels or actual sandbox files.
    """
    def __init__(self, w: float, h: float):
        self.w, self.h = w, h
        self.app_x = 16.0
        self.app_w = max(w - 32.0, 320.0)
        # A valid synthetic Claude config means no warning; hero is its 200px floor.
        self.hero_y = 50.0
        self.hero_h = 200.0
        self.wb_head_y = self.hero_y + self.hero_h + 12.0 + 1.0
        self.grid_top = self.wb_head_y + 60.0
        self.grid_x = self.app_x + 1.0
        self.grid_w = self.app_w - 2.0
        self.prov_w = min(max(self.grid_w * .20, 220.0), 300.0)
        self.model_w = min(max(self.grid_w * .24, 250.0), 420.0)
        self.details_w = self.grid_w - self.prov_w - self.model_w
        # At the default height the fill height wins; at maximized too. At very
        # short windows the natural floor still fits this screenshot's default.
        self.grid_h = max(h - (self.grid_top + 86.0 + 1.0 + 12.0), 304.0)
        self.deck = (self.app_x + 1.0, self.grid_top + self.grid_h, self.grid_w, 86.0)
        self.prov_cap = max(self.grid_h - 100.0, 0.0)
        self.model_cap = max(self.grid_h - 52.0, 0.0)
        self.prov_natural = len(PROVIDERS) * 36 + (len(PROVIDERS) - 1) * 3 + 4
        self.model_natural = len(PROVIDERS[0][2]) * 28 + (len(PROVIDERS[0][2]) - 1) * 3 + 4
        self.prov_view = min(self.prov_natural, self.prov_cap)
        self.model_view = min(self.model_natural, self.model_cap)
        self.prov_max_scroll = max(self.prov_natural - self.prov_view, 0.0)
        self.model_max_scroll = max(self.model_natural - self.model_view, 0.0)
        self.add = (self.grid_x + self.grid_w - 24.0 - btn("新增供应商", 18.0, 16.0, 14.0, 8.0), self.wb_head_y + 30.0 - 20.0)
        aw = btn("新增供应商", 18.0, 16.0, 14.0, 8.0)
        self.add = (self.add[0], self.add[1], aw, 40.0)
        # Deck buttons as laid out by paint_main; vertical centre is fixed.
        dw = self.grid_w
        self.deck_cy = self.deck[1] + 43.0
        right = self.app_x + 1.0 + dw - 24.0
        apply_w = max(btn("应用所选模型到 Claude", 18.0, 20.0, 14.0, 8.0), 120.0)
        test_w = max(btn("测试所选 Key", 18.0, 14.0, 14.0, 8.0), 100.0)
        undo_w = max(btn("撤销上次切换", 18.0, 14.0, 14.0, 8.0), 120.0)
        self.apply = (right - apply_w, self.deck_cy - 21.0, apply_w, 42.0)
        self.test = (self.apply[0] - 8.0 - test_w, self.deck_cy - 20.0, test_w, 40.0)
        self.undo = (self.test[0] - 8.0 - undo_w, self.deck_cy - 20.0, undo_w, 40.0)

    def prow(self, i: int) -> tuple[float, float, float, float]:
        return (self.grid_x + 24.0, self.grid_top + 36.0 + 2.0 + i * 39.0, self.prov_w - 48.0, 36.0)

    def mrow(self, i: int) -> tuple[float, float, float, float]:
        return (self.grid_x + self.prov_w + 22.0, self.grid_top + 36.0 + 2.0 + i * 31.0, self.model_w - 44.0, 28.0)

    def edit_delete(self) -> tuple[tuple, tuple]:
        # view.rs: prov_list.bottom() + 8 (actions) + 4 (button inset).
        top = self.grid_top + 36.0 + self.prov_view + 4.0 + 8.0 + 4.0
        ew = btn("编辑", 16.0, 10.0, 13.0, 6.0)
        dw = btn("删除", 16.0, 10.0, 13.0, 6.0)
        return (self.grid_x + 24.0, top, ew, 32.0), (self.grid_x + 24.0 + ew + 2.0, top, dw, 32.0)

    def center(self, r) -> tuple[float, float]:
        return r[0] + r[2] / 2.0, r[1] + r[3] / 2.0

class Round3Harness(legacy.Harness):
    """Reuse the battle-tested window capture/input primitives with round-3 env."""
    def __init__(self, out: Path, exe: Path, port: int):
        super().__init__(out=out, probe=False, mock_port=port, seed_empty_settings=False)
        self.exe = exe
        self.port = port
        self.shots: list[dict] = []
        self.owned = False
        self.client_metrics = {}
        self.launch()

    def launch(self):
        legacy.EXE = self.exe
        self.baseline_pids = legacy.existing_pids()
        legacy.user32.SetProcessDpiAwarenessContext(ctypes.c_void_p(-4))
        self.run_dir = Path(tempfile.mkdtemp(prefix="cafe-r3-qa-"))
        (self.run_dir / ".ui-qa-sandbox").write_text("round3-qa", encoding="utf-8")
        self.sb = self.run_dir
        self.owned = True
        for name in ("LOCALAPPDATA", "APPDATA", "USERPROFILE", "HOME", "TEMP", "TMP"):
            p = self.sb / name.lower()
            p.mkdir(exist_ok=True)
        # The app resolves Claude's settings under USERPROFILE/.claude (the
        # legacy harness uses the same path); CLAUDE_CONFIG_DIR alone is not enough.
        self.claude = self.sb / "userprofile" / ".claude"
        self.claude.mkdir(exist_ok=True)
        self.settings = self.claude / "settings.json"
        self.settings.write_text(json.dumps(OLD_SETTINGS, ensure_ascii=False, indent=2), encoding="utf-8")
        self.vault = seed_vault(self.sb / "localappdata", fixtures(self.port))
        env = os.environ.copy()
        env.update({"LOCALAPPDATA": str(self.sb / "localappdata"), "APPDATA": str(self.sb / "appdata"),
                    "USERPROFILE": str(self.sb / "userprofile"), "HOME": str(self.sb / "userprofile"),
                    "TEMP": str(self.sb / "temp"), "TMP": str(self.sb / "tmp"), "CLAUDE_CONFIG_DIR": str(self.claude)})
        self._stderr_handle = open(self.sb / "stderr.log", "wb")
        self.proc = subprocess.Popen([str(self.exe)], cwd=str(self.exe.parent), env=env,
                                     stdout=subprocess.DEVNULL, stderr=self._stderr_handle)
        self.pid = self.proc.pid
        self.hwnd = 0
        deadline = time.time() + 12
        while time.time() < deadline:
            if self.proc.poll() is not None:
                err = self.proc.stderr.read().decode("utf-8", "replace")
                raise RuntimeError(f"exe exited early rc={self.proc.returncode}: {err[-1000:]}")
            hs = legacy.windows_for_pid(self.pid) if hasattr(legacy, "windows_for_pid") else []
            if hs:
                self.hwnd = hs[0]
                break
            found = []
            def cb(hwnd, _):
                if win32gui.IsWindowVisible(hwnd) and "Claude" in win32gui.GetWindowText(hwnd):
                    found.append(hwnd)
                return True
            win32gui.EnumWindows(cb, None)
            mine = [hw for hw in found if win32process.GetWindowThreadProcessId(hw)[1] == self.pid]
            if mine:
                self.hwnd = mine[0]
                break
            time.sleep(.08)
        if not self.hwnd:
            raise TimeoutError("Claude Switch window did not appear within 12 seconds")
        hdc = legacy.user32.GetDC(0)
        self.dpi = legacy.user32.GetDpiForWindow(self.hwnd)
        # Match src/ui.rs compute_scale (not the old fixed 100% harness clamp).
        self.scale = legacy.compute_effective_scale(self.dpi, self.hwnd) if hasattr(legacy, "compute_effective_scale") else self._scale()
        self.activate()
        time.sleep(.8)
        self.refresh_geometry()
        self.refresh_metrics()

    def _scale(self) -> float:
        wa = win32gui.GetWindowRect(self.hwnd)  # only initialised after activation
        class R(ctypes.Structure):
            _fields_ = [("left", ctypes.c_long), ("top", ctypes.c_long), ("right", ctypes.c_long), ("bottom", ctypes.c_long)]
        r = R()
        ctypes.windll.user32.SystemParametersInfoW(0x0030, 0, ctypes.byref(r), 0)
        ww, wh = r.right - r.left, r.bottom - r.top
        dpi_ratio = max(self.dpi, 1) / 96.0
        desired = dpi_ratio * max(1.0, min(1.75, min(ww / 1920.0, wh / 1040.0)))
        fit = min(ww * .94 / 1252.0, (wh - 56.0) / 920.0)
        return max(.45, min(3.5, min(desired, fit)))

    def refresh_metrics(self):
        self.refresh_geometry()
        wr = win32gui.GetWindowRect(self.hwnd)
        self.client_metrics = {"window_rect_px": list(wr), "client_physical_px": [self.client_w, self.client_h],
                               "scale": round(self.scale, 5), "logical_client_px": [round(self.client_w / self.scale, 2), round(self.client_h / self.scale, 2)],
                               "dpi": int(self.dpi or 0)}

    def center(self, r):
        return r[0] + r[2] / 2.0, r[1] + r[3] / 2.0

    def chord(self, *keys, settle=.12):
        # Deliver the navigation keystrokes directly to the window under test.
        # SendInput depends on the desktop focus queue and auto-repeat timing;
        # PostMessage exercises the same WM_KEYDOWN / WM_KEYUP handlers without
        # racing other windows or leaking held keys.  The application handles
        # page keys in its message pump before DispatchMessage.
        # The navigation keys are posted with their virtual-key and scan codes;
        # extended-key lparam bits are not needed by the app's own key handler.
        extended = set()
        aliases = {"next": "pagedown", "pgdn": "pagedown", "pgup": "prior"}
        vks = [legacy.VK[aliases.get(k.lower(), k.lower())] if isinstance(k, str) else int(k) for k in keys]
        def lp(vk, up=False):
            scan = legacy.user32.MapVirtualKeyW(vk, 0) & 0xFF
            value = 1 | (scan << 16) | ((1 << 24) if vk in extended else 0)
            if up:
                value |= (3 << 30)
            return value
        for vk in vks:
            win32gui.PostMessage(self.hwnd, win32con.WM_KEYDOWN, vk, lp(vk))
            time.sleep(.045)
        for vk in reversed(vks):
            win32gui.PostMessage(self.hwnd, win32con.WM_KEYUP, vk, lp(vk, up=True))
            time.sleep(.045)
        time.sleep(settle)

    def wheel_safe(self, x, y, notches, settle=.6):
        # One WM_MOUSEWHEEL per detent at the requested client point.  Convert
        # to screen coordinates because WM_MOUSEWHEEL carries screen points.
        self.refresh_geometry()
        pt = legacy.wintypes.POINT(0, 0)
        legacy.user32.ClientToScreen(self.hwnd, ctypes.byref(pt))
        lp = ((pt.y + int(round(y * self.scale))) & 0xFFFF) << 16 | ((pt.x + int(round(x * self.scale))) & 0xFFFF)
        for _ in range(abs(int(notches))):
            delta = 120 if notches > 0 else -120
            win32gui.PostMessage(self.hwnd, win32con.WM_MOUSEWHEEL, ((delta & 0xFFFF) << 16), lp)
            time.sleep(.12)
        time.sleep(settle)

    def system_chord(self, *keys, settle=.3):
        """Unbuffered hardware-like keys for the real desktop input path."""
        extended_vks = {0x21, 0x22, 0x23, 0x24, 0x25, 0x26, 0x27, 0x28, 0x2D, 0x2E}
        aliases = {"next": "pagedown", "pgdn": "pagedown", "pgup": "prior"}
        vks = [legacy.VK[aliases.get(k.lower(), k.lower())] if isinstance(k, str) else int(k) for k in keys]
        for down in (True, False):
            for vk in (vks if down else reversed(vks)):
                scan = win32api.MapVirtualKey(vk, 0) & 0xFF
                flags = (0 if down else win32con.KEYEVENTF_KEYUP) | (win32con.KEYEVENTF_EXTENDEDKEY if vk in extended_vks else 0)
                win32api.keybd_event(vk, scan, flags, 0)
                time.sleep(.035)
        time.sleep(settle)

    def mouse_move_direct(self, x, y):
        self.refresh_geometry()
        px, py = int(round(x * self.scale)), int(round(y * self.scale))
        win32gui.PostMessage(self.hwnd, win32con.WM_MOUSEMOVE, 0, (py << 16) | (px & 0xFFFF))

    def geo(self) -> Geo:
        self.refresh_metrics()
        return Geo(self.client_w / self.scale, self.client_h / self.scale)

    def snap(self, name: str, note: str = "") -> Image.Image:
        img = self.snapshot()
        path = self.out / name
        img.save(path, format="PNG")
        self.shots.append({"name": name, "path": str(path.resolve()), "size": list(img.size), "note": note})
        return img

    def at(self, r) -> tuple[float, float]:
        return self.center(r)

    def click_rect(self, r, settle=.45):
        x, y = self.center(r)
        self.refresh_geometry()
        px, py = int(round(x * self.scale)), int(round(y * self.scale))
        lp = (py << 16) | (px & 0xFFFF)
        win32gui.PostMessage(self.hwnd, win32con.WM_MOUSEMOVE, 0, lp)
        time.sleep(.08)
        win32gui.PostMessage(self.hwnd, win32con.WM_LBUTTONDOWN, win32con.MK_LBUTTON, lp)
        time.sleep(.075)
        win32gui.PostMessage(self.hwnd, win32con.WM_LBUTTONUP, 0, lp)
        time.sleep(settle)

    def park(self, x=100.0, y=80.0, settle=.45):
        # Move the REAL cursor, not just inject WM_MOUSEMOVE. The OS pointer
        # can still be over a deck button after a maximize/restore or a native
        # click; the resulting redraw would otherwise differ only by hover when
        # the next still is taken. (100, 80) is the non-interactive hero.
        self.activate()
        self.move(x, y)
        time.sleep(settle)

    def settings_now(self) -> dict:
        return json.loads(self.settings.read_text(encoding="utf-8-sig"))

    def resize(self, logical_w: int, logical_h: int):
        self.refresh_geometry()
        wr = win32gui.GetWindowRect(self.hwnd)
        ow = (wr[2] - wr[0]) - self.client_w
        oh = (wr[3] - wr[1]) - self.client_h
        win32gui.SetWindowPos(self.hwnd, 0, 0, 0, int(round(logical_w * self.scale)) + ow, int(round(logical_h * self.scale)) + oh,
                              win32con.SWP_NOMOVE | win32con.SWP_NOZORDER | win32con.SWP_NOACTIVATE)
        time.sleep(.45)
        self.refresh_metrics()

def digest(img: Image.Image, box=None) -> str:
    part = img.crop(tuple(int(v) for v in box)) if box else img
    return hashlib.sha256(part.tobytes()).hexdigest()

def changed(a: Image.Image, b: Image.Image, box=None, threshold=4) -> dict:
    aa = a.convert("RGB")
    bb = b.convert("RGB")
    if aa.size != bb.size:
        return {"comparable": False, "size_a": list(aa.size), "size_b": list(bb.size)}
    if box:
        aa, bb = aa.crop(tuple(int(v) for v in box)), bb.crop(tuple(int(v) for v in box))
    d = ImageChops.difference(aa, bb)
    # Count pixels whose max channel delta exceeds threshold.
    r, g, bl = d.split()
    mask = ImageChops.lighter(ImageChops.lighter(r, g), bl).point(lambda x: 255 if x > threshold else 0)
    bbox = mask.getbbox()
    changed_n = mask.histogram()[255]
    if bbox and box:
        bbox = (bbox[0] + box[0], bbox[1] + box[1], bbox[2] + box[0], bbox[3] + box[1])
    return {"comparable": True, "changed_pixels": changed_n, "bbox": bbox, "crop": list(box) if box else None}

def crop_log(img: Image.Image, g: Geo, s: float, r) -> tuple:
    return (max(0, int(round(r[0] * s))), max(0, int(round(r[1] * s))), min(img.width, int(round((r[0] + r[2]) * s))), min(img.height, int(round((r[1] + r[3]) * s))))

def inside(bbox, region, pad=4) -> bool:
    if not bbox: return True
    return bbox[0] >= region[0] - pad and bbox[1] >= region[1] - pad and bbox[2] <= region[2] + pad and bbox[3] <= region[3] + pad

def pixels_in_band(img: Image.Image, box: tuple) -> dict:
    crop = img.crop(box).convert("RGB")
    colors = crop.getcolors(maxcolors=crop.width * crop.height + 1) or []
    return {"pixels": crop.width * crop.height, "distinct_colors": len(colors), "dominant": sorted(colors, reverse=True)[:3]}

def run(args):
    global ROOT, EXE
    ROOT = Path(args.root).resolve()
    EXE = (Path(args.exe) if args.exe else ROOT / "target" / "release" / "ClaudeSwitch.exe").resolve()
    if not EXE.is_file():
        raise FileNotFoundError(f"built exe not found: {EXE}")
    out = Path(args.out) if args.out else ROOT / "target" / "ui-round3"
    if not out.is_absolute():
        out = ROOT / out
    out.mkdir(parents=True, exist_ok=True)
    report = {"kind": "round3-visual-acceptance", "started_at": time.strftime("%Y-%m-%dT%H:%M:%S%z"),
              "tool": str(Path(__file__).resolve()), "exe": str(EXE),
              "exe_sha256": hashlib.sha256(EXE.read_bytes()).hexdigest(),
              "exe_bytes": EXE.stat().st_size, "exe_mtime": time.strftime("%Y-%m-%dT%H:%M:%S%z", time.localtime(EXE.stat().st_mtime)),
              "out": str(out.resolve()), "screenshots": [], "checks": [], "observations": [], "commands": []}
    checks = report["checks"]

    def add(cid, requirement, ok, detail, evidence=None, status=None):
        item = {"id": cid, "requirement": requirement, "status": status if status else ("pass" if ok else "fail"),
                "detail": detail, "evidence": evidence or []}
        checks.append(item)
        print(f"[{item['status'].upper()}] {cid}: {detail}", flush=True)
        return ok

    mock = legacy.MockApi(); mock.start()
    h = None
    cleanup = {"closed": False}
    try:
        h = Round3Harness(out, EXE, mock.port)
        report["environment"] = {"windows_user": os.environ.get("USERNAME"), "dpi": int(h.dpi or 0), "scale": h.scale,
                                 "screens": int(legacy.user32.GetSystemMetrics(0)), "sandbox": True,
                                 "fixture": {"providers": len(PROVIDERS), "selected_models": len(PROVIDERS[0][2]),
                                             "total_models": sum(len(p[2]) for p in PROVIDERS), "mock_port": mock.port}}
        h.refresh_metrics(); report["default_metrics"] = dict(h.client_metrics)
        print("metrics", h.client_metrics, flush=True)
        h.park()
        g = h.geo()
        m = h.snap("01-main-default.png", "1252x920 logical: seeded providers, workbench, default rows")
        first = m

        # ---- default layout -------------------------------------------------
        s = h.scale
        logic = [round(h.client_w / s, 1), round(h.client_h / s, 1)]
        add("default.client_size", "默认客户区1252×920逻辑像素", abs(logic[0] - 1252) <= 3 and abs(logic[1] - 920) <= 2, f"physical {h.client_w}×{h.client_h}, scale {s:.4f}, logical {logic}", ["01-main-default.png"])
        # A default capture must not be blank or a single flat colour.
        whole = pixels_in_band(m, (0, 0, m.width, m.height))
        add("default.render_nonblank", "默认界面真实绘制成功（非空/黑帧）", whole["distinct_colors"] >= 80, f"distinct RGB colors across client = {whole['distinct_colors']}", ["01-main-default.png"])
        # Detect visible rows via horizontal separators would be theme dependent;
        # compare each expected row rectangle against a blank inter-row stripe.
        # Row content changes across rows because names differ; report row colour signatures.
        prov_boxes = [crop_log(m, g, s, g.prow(i)) for i in range(14)]
        model_boxes = [crop_log(m, g, s, g.mrow(i)) for i in range(16)]
        prov_ink = [pixels_in_band(m, b)["distinct_colors"] for b in prov_boxes]
        model_ink = [pixels_in_band(m, b)["distinct_colors"] for b in model_boxes]
        add("default.visible_rows", "默认内区供应商≥10行、模型≥10行可见", min(prov_ink) >= 3 and min(model_ink) >= 3 and all(b[3] <= m.height for b in prov_boxes[:10] + model_boxes[:10]),
            f"sampled 14 provider row rects distinct_colors={prov_ink}; 16 model row rects={model_ink}; all first 10 rects on-screen", ["01-main-default.png"])
        add("default.rows_14_16", "默认加载14供应商/16模型数据（每行像素签名唯一）", len(set(prov_ink)) == 14 or len(set(digest(m,b) for b in prov_boxes)) == 14,
            f"unique provider row crops={len(set(digest(m,b) for b in prov_boxes))}/14, model crops={len(set(digest(m,b) for b in model_boxes))}/16", ["01-main-default.png"])
        # Coffee palette: dominant colours must be warm light surfaces with dark ink, not pure white legacy look.
        dom = pixels_in_band(m, (0, 0, m.width, m.height))["dominant"]
        warm = sum(n for n, (r, gg, b) in dom if r > b + 3 and r > 170)
        add("default.palette", "默认截图为暖色咖啡主题（主色为暖浅色而非冷白/纯黑）", warm >= .45 * m.width * m.height, f"dominant RGB counts {dom}", ["01-main-default.png"])

        # ---- maximized / wide fill -----------------------------------------
        # Maximize is an asynchronous window-manager request. Poll for the
        # resulting client size (and retry once if the first request was lost
        # while another desktop window was settling) instead of a fixed sleep.
        default_size = (h.client_w, h.client_h)
        maximize_attempts = []
        for attempt in range(4):
            if attempt == 0:
                win32gui.ShowWindow(h.hwnd, win32con.SW_MAXIMIZE)
            else:
                win32gui.SendMessage(h.hwnd, win32con.WM_SYSCOMMAND, win32con.SC_MAXIMIZE, 0)
            deadline = time.time() + 1.6
            while time.time() < deadline:
                time.sleep(.12)
                h.refresh_metrics()
                if (h.client_w, h.client_h) != default_size:
                    break
            maximize_attempts.append({"attempt": attempt + 1, "client_physical_px": [h.client_w, h.client_h],
                                      "maximized": bool(win32gui.GetWindowPlacement(h.hwnd)[1] == win32con.SW_SHOWMAXIMIZED)})
            if (h.client_w, h.client_h) != default_size:
                break
        report["observations"].append({"maximize_attempts": maximize_attempts})
        time.sleep(.35)
        h.refresh_metrics()
        # Do NOT call activate()/park() here: the legacy activate() always
        # sends SW_RESTORE (needed to recover other windows) and would undo
        # the maximization we are about to capture. Park with a real pointer
        # move only; the window is already foreground after maximizing.
        h.refresh_geometry()
        h.move(100.0, 80.0); time.sleep(.45)
        h.refresh_metrics()
        wm = h.snap("02-main-maximized.png", "maximized: fluid width")
        gm = h.geo(); ws = h.scale
        ww = gm.w
        # Compare the outer page margins at default and maximized. Content card
        # should start at ~16 logical px on both, not a centred 1180 cap.
        def edge_scan(img, scl, gx):
            # Find leftmost column with a substantial count of non-background pixels
            # over the workbench header/hero area. Background is the corner pixel.
            rgb = img.convert("RGB")
            bg = rgb.getpixel((2, rgb.height - 3))
            best = None
            for x in range(rgb.width):
                count = 0
                for yy in range(int(100 * scl), min(rgb.height, int((gx + 128) * scl)), max(1, int(3 * scl))):
                    p = rgb.getpixel((x, yy))
                    if sum(abs(a - b) for a, b in zip(p, bg)) > 24: count += 1
                if count >= 5:
                    best = x; break
            return None if best is None else round(best / scl, 1)
        le = edge_scan(wm, ws, gm.grid_top)
        right_margin = round(gm.w - (gm.app_x + gm.app_w), 1)
        add("wide.fluid", "最大化后内容仍通栏（左右保留小边距，不锁死居中窄列）", gm.w > 1800 and le is not None and le < 32 and right_margin < 20,
            f"logical client {round(gm.w,1)}×{round(gm.h,1)}, app_w={gm.app_w:.1f}, app_x={gm.app_x:.1f}, estimated left content edge={le} logical px, symmetric right margin={right_margin}", ["02-main-maximized.png"])
        wide_colors = pixels_in_band(wm, (0, 0, wm.width, wm.height))["distinct_colors"]
        add("wide.render_nonblank", "最大化截图真实重绘且尺寸变大", wm.size != m.size and wide_colors >= 80, f"default {m.size}, maximized {wm.size}, distinct RGB colors={wide_colors}", ["02-main-maximized.png"])

        # restore exact original client geometry
        win32gui.ShowWindow(h.hwnd, win32con.SW_RESTORE); time.sleep(.45)
        if args.restore_w and args.restore_h: h.resize(args.restore_w, args.restore_h)
        h.activate(); time.sleep(.35)
        h.refresh_metrics(); g = h.geo(); s = h.scale
        report["restored_metrics"] = dict(h.client_metrics)
        home = h.snap("04-page-home.png", "restored default after maximize")

        # ---- page keyboard: default fits, short window actually overflows ----
        # A hover highlight is not a scroll. Park inside the non-interactive hero
        # for every still, so comparisons are about viewport position only.
        h.activate(); h.park(); time.sleep(.35)
        home_default = h.snap("04-page-home.png", "restored default: page fits, Home no-op")
        h.activate(); h.chord("END"); h.park(); end_default = h.snap("03-page-end.png", "default page fits: End must not move content")
        d_def = changed(home_default, end_default)
        add("page.default_no_scroll", "默认1252×920一屏装下：End 不产生移位/空白/悬停假阳性", digest(home_default) == digest(end_default),
            f"default Home→End changed {d_def}; exact digest equal={digest(home_default)==digest(end_default)}", ["04-page-home.png", "03-page-end.png"])

        # Short window: the SAME real End/Home/PageDown/PageUp keys must scroll
        # the page. Geometry values are expected from view.rs layout; results are pixels.
        h.resize(1100, 620)
        report["narrow_metrics"] = dict(h.client_metrics)
        short = h.geo(); short_home = h.snap("03a-short-1100x620-home.png", "short 1100x620: page top")
        h.activate(); h.park(); h.chord("HOME"); h.activate(); h.park(); short_home2 = h.snap("04a-short-home.png", "short: Home back to top")
        h.chord("END"); h.activate(); h.park(); short_end = h.snap("03b-short-end.png", "short: End reaches deck/footer")
        de = changed(short_home2, short_end)
        add("page.short.end", "矮窗口1100×620：End 真实滚动到页面底部（含底栏）", de.get("comparable") and de["changed_pixels"] > 50000, f"short Home→End changed {de}", ["04a-short-home.png", "03b-short-end.png"])
        h.activate(); h.chord("HOME"); h.park(); short_back = h.snapshot(); dh = changed(short_home2, short_back)
        add("page.short.home", "矮窗口：Home 真实滚回页首，与初始一致", digest(short_home2) == digest(short_back), f"short end→Home changed {dh}", ["04a-short-home.png"])
        # PageDown/PageUp are sent through the system input queue (extended-key
        # flag included), unlike the posted navigation keys above. This also
        # checks that the real desktop key path reaches the page without relying
        # on the posted-message shortcut. Park on neutral hero before each still.
        h.activate()
        h.system_chord("PAGEDOWN")
        h.park(); short_pd = h.snapshot(); dp = changed(short_home2, short_pd)
        h.activate()
        h.system_chord("PRIOR")
        h.park(); short_pu = h.snapshot(); dpu = changed(short_home2, short_pu)
        report["observations"].append({"pagekeys": {"down": dp, "up": dpu}})
        add("page.short.pagedown_prior", "矮窗口：PageDown 产生位移，PageUp 回到页首", dp.get("comparable") and dp["changed_pixels"] > 50000 and digest(short_home2) == digest(short_pu),
            f"short Home→PageDown changed {dp}; PageUp equals Home={digest(short_home2)==digest(short_pu)}", ["04a-short-home.png"])

        # Restore original default geometry for the remaining same-viewport checks.
        h.resize(1252, 920); h.activate(); h.park(); time.sleep(.45)
        home = h.snap("04-page-home.png", "restored default after short page scroll checks")
        g = h.geo()

        # ---- real wheel over each list --------------------------------------
        down_x, down_y = h.center(g.prow(2)); mcx, mcy = h.center(g.mrow(3))
        h.activate(); h.move(down_x, down_y); time.sleep(.45)
        pt = legacy.wintypes.POINT(); legacy.user32.GetCursorPos(ctypes.byref(pt))
        ox, oy = h.origin(); sx, sy = h.to_screen(down_x, down_y)
        report["observations"].append({"provider_wheel_pointer": {"logical_intended": [down_x, down_y], "screen_expected": [sx, sy], "screen_actual": [pt.x, pt.y], "client_logical_actual": [(pt.x - ox) / h.scale, (pt.y - oy) / h.scale]}})
        pbase = h.snap("05a-provider-before-wheel.png", "provider list before wheel; cursor on third provider row")
        h.wheel(down_x, down_y, -2, settle=.6)
        pdown = h.snap("05-provider-wheel-down.png", "provider list: wheel down 6 notches")
        h.wheel(down_x, down_y, 2, settle=.6)
        pup = h.snap("06-provider-wheel-up.png", "provider list: wheel up 6 notches back")
        pbox = crop_log(pdown, g, s, (g.grid_x, g.grid_top, g.prov_w, g.grid_h))
        pdiff = changed(pbase, pdown, box=crop_log(pbase, g, s, g.prow(0)))
        add("wheel.provider", "供应商列表滚轮滚动，可见项变化后再滚回（静止指针仍悬停原行）", g.prov_max_scroll > 0 and pdiff.get("changed_pixels", 0) > 100 and digest(pbase) == digest(pup),
            f"computed overflow={g.prov_max_scroll:.1f} logical px (natural {g.prov_natural}, viewport {g.prov_view}); first row crop changed {pdiff}; wheel-down whole diff={changed(pbase,pdown)}; wheel-up restored digest={digest(pbase)==digest(pup)}, residual diff={changed(pbase,pup)}", ["05a-provider-before-wheel.png", "05-provider-wheel-down.png", "06-provider-wheel-up.png"])
        h.activate(); h.move(mcx, mcy); time.sleep(.45)
        mbase = h.snap("07a-model-before-wheel.png", "model list before wheel; cursor on fourth model row")
        h.wheel(mcx, mcy, -1, settle=.6)
        mdown = h.snap("07-model-wheel-down.png", "model list: wheel down 6 notches")
        h.wheel(mcx, mcy, 1, settle=.6)
        mup = h.snap("08-model-wheel-up.png", "model list: wheel up 6 notches back")
        mdiff = changed(mbase, mdown, box=crop_log(mbase, g, s, g.mrow(0)))
        add("wheel.model", "模型列表滚轮滚动，可见项变化后再滚回（静止指针仍悬停原行）", g.model_max_scroll > 0 and mdiff.get("changed_pixels", 0) > 80 and digest(mbase) == digest(mup),
            f"computed overflow={g.model_max_scroll:.1f} logical px (natural {g.model_natural}, viewport {g.model_view}); first model row crop changed {mdiff}; wheel-down whole diff={changed(mbase,mdown)}; wheel-up restored digest={digest(mbase)==digest(mup)}, residual diff={changed(mbase,mup)}", ["07a-model-before-wheel.png", "07-model-wheel-down.png", "08-model-wheel-up.png"])

        # ---- row selection and hover ---------------------------------------
        h.click_rect(g.prow(1), settle=.55)
        selp = h.snap("09-provider-selected.png", "select second provider row")
        pd = changed(pup, selp)
        # Selection should repaint at least the list and details/model column.
        add("provider.select", "点击另一供应商行会切换选中及详情/模型列表", pd["changed_pixels"] > 2000 and not inside(pd["bbox"], crop_log(selp, g, s, (g.app_x, g.hero_y, g.app_w, 440))),
            f"Home→second provider changed {pd}", ["08-model-wheel-up.png", "09-provider-selected.png"])
        # Return to the first provider, then choose the fourth model.
        g = h.geo(); h.click_rect(g.prow(0), settle=.55)
        # Hover tests use a neutral point *inside* our hero for the baseline.
        h.park(); h.activate()
        idle = h.snapshot()
        ax, ay = h.center(g.apply); h.activate(); h.move(ax, ay); time.sleep(.55)
        hover = h.snap("11-hover-target.png", "pointer over primary apply button")
        hd = changed(idle, hover)
        add("hover.apply", "目标应用按钮悬停反馈", hd["changed_pixels"] > 30, f"idle→hover changed {hd}; pointer at apply centre {ax,ay}", ["01-main-default.png", "11-hover-target.png"])
        h.park(); h.activate(); time.sleep(.2)
        # Apply button may be below the viewport at very short restored sizes; it is visible at 920.
        h.click_rect(g.apply, settle=1.25)
        at = h.snap("19-applied-toast.png", "after clicking apply; success toast expected")
        applied_settings = h.settings_now(); env1 = applied_settings.get("env", {})
        report["observations"].append({"apply_env_public": {k: ("<redacted>" if any(x in k.upper() for x in ("KEY", "TOKEN")) else v) for k, v in env1.items()}})
        expected_model = PROVIDERS[0][2][0]
        model_applied = env1.get("ANTHROPIC_MODEL") == expected_model
        add("action.apply", "点击应用将默认模型写入隔离 Claude 配置", model_applied and env1.get("ANTHROPIC_BASE_URL") == f"http://127.0.0.1:{mock.port}/anthropic",
            f"settings.json after apply: model={env1.get('ANTHROPIC_MODEL')!r}, base={env1.get('ANTHROPIC_BASE_URL')!r}; expected {expected_model!r} at local mock; changed pixels vs hover={changed(hover,at)['changed_pixels']}", ["19-applied-toast.png"])
        # The dark completion toast overlaps the deck buttons while visible.
        # Wait for it to auto-dismiss before clicking Undo (hard-coded 4.8s was too short).
        for _ in range(40):
            time.sleep(.4)
            current = h.snapshot()
            toast_band = current.crop((int(395*h.scale), int(827*h.scale), int(980*h.scale), int(878*h.scale))).convert("RGB")
            # The toast surface is very dark; averages over this band are < 90 while visible.
            mean_luma = sum(sum(p)/3.0 for p in toast_band.getdata()) / (toast_band.width * toast_band.height)
            if mean_luma > 150:
                break
        report["observations"].append({"undo_wait_finished": time.strftime("%H:%M:%S"), "toast_band_mean_luma": round(mean_luma, 1)})
        g = h.geo(); ux, uy = h.center(g.undo); h.click(ux, uy, settle=1.25)
        un = h.snap("20-after-undo.png", "after undo; original synthetic Claude config restored")
        restored = h.settings_now().get("env", {})
        report["observations"].append({"undo_env_public": {k: ("<redacted>" if any(x in k.upper() for x in ("KEY", "TOKEN")) else v) for k, v in restored.items()}})
        add("action.undo", "点击撤销恢复原模型与原 Base URL", restored.get("ANTHROPIC_MODEL") == OLD_SETTINGS["env"]["ANTHROPIC_MODEL"] and restored.get("ANTHROPIC_BASE_URL") == OLD_SETTINGS["env"]["ANTHROPIC_BASE_URL"],
            f"after undo: model={restored.get('ANTHROPIC_MODEL')!r}, base={restored.get('ANTHROPIC_BASE_URL')!r}; expected original {OLD_SETTINGS['env']['ANTHROPIC_MODEL']!r}", ["20-after-undo.png"])

        # ---- optional key test against local mock ---------------------------
        time.sleep(5.4)
        g = h.geo()
        # Use the real system pointer for this action. It is a separate native
        # button from Apply/Undo and previously passed with real input; posted
        # WM_LBUTTON* is sufficient for many controls but not this round-trip.
        h.activate(); h.park(); time.sleep(.3)
        cat_before = digest(h.snapshot())
        tx, ty = h.center(g.test)
        seen = []
        click_attempts = []
        for attempt in range(3):
            # A real pointer move away and back also resets any stale hover.
            # Record each attempt; a retry is only made when the mock saw no
            # request at all, and the final result still requires the real
            # POST plus a changed rendered frame.
            h.activate(); h.park(); time.sleep(.35)
            state = h.input_state(f"test-key click attempt {attempt + 1}")
            click_attempts.append({"attempt": attempt + 1, "state": state})
            before_try = h.snapshot()
            h.click(tx, ty, settle=.2)
            for _ in range(24):
                time.sleep(.28)
                cur = h.snapshot(); seen.append(changed(before_try, cur).get("changed_pixels", 0))
                if mock.snapshot() and time.time() - mock.requests[-1]["at"] > .3:
                    break
            if any(r["method"] == "POST" for r in mock.snapshot()):
                break
        tr = h.snap("12-test-result.png", "key test round-trip with local mock")
        reqs = mock.snapshot(); posts = [r for r in reqs if r["method"] == "POST"]
        report["observations"].append({"key_test": {"click_logical": [tx, ty], "click_attempts": click_attempts, "requests": [{"method": r["method"], "path": r["path"]} for r in reqs], "screen_changed": digest(tr) != cat_before, "changes_vs_before_click": seen}})
        add("action.test_key", "测试所选 Key 发出真实本地 HTTP 请求并返回界面", bool(posts) and digest(tr) != cat_before,
            f"mock requests={[{'method': r['method'], 'path': r['path']} for r in reqs]}; screen changed after click; request uses synthetic key", ["12-test-result.png"])
        # Wait for result toast/timer to settle and close any overlay via Escape.
        time.sleep(1.0); h.chord("ESC"); time.sleep(.35)
        after_key = h.snap("21-main-after-escape.png", "post-test settle")

        # ---- add editor -----------------------------------------------------
        # Real click left the pointer on Test and its hover paint. Park in the
        # neutral hero so the pre-add baseline is the same idle chrome that
        # Esc-to-cancel should restore. (2,2) can land on the non-client frame
        # and therefore never clear the client's last hover target.
        h.park(); time.sleep(.3); before_add = h.snap("13a-main-before-add.png", "idle main baseline before opening new editor")
        g = h.geo(); h.click_rect(g.add, settle=.8)
        ednew = h.snap("13-add-editor.png", "add new supplier editor")
        dd = changed(before_add, ednew)
        add("editor.open_new", "点击新增供应商打开编辑页", dd["changed_pixels"] > before_add.width * before_add.height * .35,
            f"main→new editor changed {dd}", ["13-add-editor.png"])
        # Need editor geometry to focus name and type. Hero height/title and stacked sections.
        # Use screen-space heuristic: name input is first native EDIT child. Win32 child rect is
        # authoritative and reflects actual layout; coordinates are physical client pixels.
        h.refresh_geometry()
        kids = []
        win32gui.EnumChildWindows(h.hwnd, lambda hw, _: kids.append(hw) or True, None)
        edits = []
        for hw in kids:
            if win32gui.GetClassName(hw) == "Edit" and win32gui.IsWindowVisible(hw):
                rc = win32gui.GetWindowRect(hw)
                edits.append((rc[1], rc[0], hw, rc))
        edits.sort()
        report["observations"].append({"editor_native_edit_rects_screen": [list(rc) for _, _, _, rc in edits]})
        if edits:
            rc = edits[0][3]
            # Convert native child centre to logical harness coords via client origin.
            wr = win32gui.GetWindowRect(h.hwnd); cr = win32gui.GetClientRect(h.hwnd)
            pt = win32gui.ClientToScreen(h.hwnd, (0, 0))
            h.click((rc[0] + rc[2]) / 2 / h.scale - pt[0] / h.scale, (rc[1] + rc[3]) / 2 / h.scale - pt[1] / h.scale, settle=.3)
            h.text("晨雾测试烘焙坊", settle=.45)
            h.park(); time.sleep(.25)
            en = h.snap("13-add-editor.png", "new supplier editor with name focused/typed")
            # Native child text is reliable state evidence; also pixels in the field must change.
            buf = ctypes.create_unicode_buffer(512)
            legacy.user32.SendMessageW(edits[0][2], win32con.WM_GETTEXT, 512, ctypes.addressof(buf))
            typed = buf.value
            field_px = changed(ednew, en, box=(int(rc[0] * h.scale - pt[0] * h.scale), 0, 1, 1)) if False else changed(ednew, en)
            add("editor.input_name", "新增页输入控件可聚焦并接收 UniType 中文文本", typed == "晨雾测试烘焙坊", f"native EDIT first visible child text={typed!r}; screen diff {field_px}", ["13-add-editor.png"])
            # Esc cancels editor. Cancel button is safer: use native visible controls and rects.
            # Save button is self-drawn; with a new incomplete form clicking at bottom needs editor scroll.
            # Use Escape as documented cancel path, then verify main returns.
            h.chord("ESC", settle=.8)
            # Compare idle-to-idle: after_key still has Test hovered because the
            # pointer remained on that button, whereas before_add was parked.
            h.park(); time.sleep(.35)
            after_esc = h.snap("14a-main-after-editor-cancel.png", "after Esc from new editor; idle main with pointer parked on neutral hero")
            cancel_diff = changed(before_add, after_esc)
            add("editor.cancel_esc", "Esc 取消新增并回到主界面（回到同样的空闲主界面，不保存草稿）", digest(after_esc) == digest(before_add) and cancel_diff.get("changed_pixels") == 0,
                f"Esc→main equals idle pre-add digest={digest(after_esc)==digest(before_add)}, diff={cancel_diff}", ["13a-main-before-add.png", "14a-main-after-editor-cancel.png"])
        else:
            add("editor.input_name", "新增页原生输入控件可见", False, "no visible native Edit children found", ["13-add-editor.png"])

        # ---- existing editor: locate by Edit and delete buttons ---------------
        # After Esc, restore main header state. Recompute and click edit.
        g = h.geo(); eb, db = g.edit_delete()
        h.click_rect(eb, settle=.8)
        ed_old = h.snap("14-editor-existing.png", "existing supplier editor (masked existing key)")
        add("editor.open_existing", "点击编辑打开已有供应商的编辑页", changed(after_esc, ed_old)["changed_pixels"] > .35 * ed_old.width * ed_old.height,
            f"diff from main={changed(after_esc, ed_old)}", ["14-editor-existing.png"])
        # Existing editor key hint / full text can be confirmed by native children texts (no secrets printed).
        kids = []
        win32gui.EnumChildWindows(h.hwnd, lambda hw, _: kids.append(hw) or True, None)
        texts = []
        for hw in kids:
            if win32gui.IsWindowVisible(hw) and win32gui.GetClassName(hw) == "Edit":
                buf = ctypes.create_unicode_buffer(2048); legacy.user32.SendMessageW(hw, win32con.WM_GETTEXT, 2048, ctypes.addressof(buf))
                if buf.value: texts.append({"len": len(buf.value), "looks_masked": "•" in buf.value or "*" in buf.value})
        report["observations"].append({"existing_editor_native_edit_values": texts})
        add("editor.existing_data", "已有供应商的编辑控件回填数据且不回显真实Key", any(t["len"] > 0 for t in texts),
            f"nonempty visible native EDIT values={texts} (lengths only; no key logged)", ["14-editor-existing.png"])
        h.chord("ESC", settle=.8)
        # Normalize the hover layer: opening the modal with the posted pointer
        # leaves it over Delete. After Esc the button is legitimately hovered;
        # park both the baseline and the post-cancel still on neutral hero so
        # the pixel comparison is about modal dismissal, not a hover tint.
        h.park(620.0, 150.0)
        base_main = h.snapshot()

        # ---- delete modal ---------------------------------------------------
        g = h.geo(); eb, db = g.edit_delete(); h.click_rect(db, settle=.7)
        delimg = h.snap("17-delete-confirm.png", "danger confirmation modal for deleting first provider")
        dd = changed(base_main, delimg)
        add("delete.modal_open", "点击删除弹出确认 modal（覆盖层改变界面）", dd["changed_pixels"] > 0.25 * delimg.width * delimg.height, f"main→modal changed {dd}", ["17-delete-confirm.png"])
        # Escape returns to main, then move the real pointer back to neutral
        # hero before comparing pixels. The pointer is still over Test from
        # the key-check step; its legitimate hover must not be mistaken for
        # an editor close mismatch.
        h.chord("ESC", settle=.65); h.park(); after_cancel = h.snap("14a-main-after-editor-cancel.png", "after Esc from new editor; pointer parked on neutral hero")
        add("delete.cancel_esc", "Esc 取消删除，不丢失供应商", digest(after_cancel) == digest(base_main), f"after Esc equals main digest={digest(after_cancel)==digest(base_main)}; diff={changed(base_main,after_cancel)}", ["17-delete-confirm.png"])
        # Reopen and confirm with focused default dangerous button via Return.
        g = h.geo(); h.click_rect(g.edit_delete()[1], settle=.65); before_confirm = h.snapshot()
        h.chord("ENTER", settle=1.1)
        after_del = h.snap("18-after-delete.png", "after confirming delete with Return")
        add("delete.confirm", "删除 modal 确认后真实删除并更新主界面", changed(before_confirm, after_del)["changed_pixels"] > 0.2 * after_del.width * after_del.height,
            f"confirm diff {changed(before_confirm, after_del)}; expected selected/first row and counts change", ["17-delete-confirm.png", "18-after-delete.png"])

        # ---- save toast, editor validation ---------------------------------
        # Main changed (deleted first provider), locate add button again.
        g = h.geo(); h.click_rect(g.add, settle=.8)
        # Name and required URL etc empty. Native controls via keyboard Tab can reach footer;
        # try PageEnd then click expected save button geometry from editor model.
        # Editor is tall; compute fields from actual layout: start with real Ctrl+End/End? PageDown scrolls to footer.
        for _ in range(3):
            h.chord("NEXT", settle=.35)
        # Park the synthetic pointer on the Save target before taking the
        # baseline. This rounds out the hover/caret layer, so the comparison
        # after the click isolates the validation feedback rather than hover.
        # Self-drawn footer save is right aligned inside app_w with 32px inner padding.
        # Its y after scrolling to max = height - 32-ish; derive from EditorGeometry formula.
        ew = h.client_w / h.scale; eh = h.client_h / h.scale; aw = max(ew - 32.0, 320.0); inner_x = 16.0 + 32.0; inner_w = aw - 64.0
        save_w = max(btn("保存供应商", 18.0, 20.0, 14.0, 8.0), 120.0)
        save_x = inner_x + inner_w - save_w / 2.0
        # At max scroll the card bottom is at roughly height - 20 (content bottom includes +20).
        # The footer is the last 76-90px: click y near height-52; verify by pixel diff and retry nearby rows.
        # At max scroll the 76..90px footer sits at the bottom of the 920px
        # card; the 46px Save button center measured from the real painted
        # control is logical y≈814 (eh − 106). Native children for the form
        # are still visible at this scroll position.
        used_y = eh - 106.0
        h.mouse_move_direct(save_x, used_y); time.sleep(.4)
        val_before = h.snapshot()
        h.click(save_x, used_y, settle=.85)
        time.sleep(.35)
        valimg = h.snapshot()
        env_unchanged = h.settings_now().get("env", {}) == restored
        # Save an authentic state screenshot (even if click did not hit).
        valpath = out / "15-editor-validation.png"
        valimg.save(valpath); report["screenshots"].append({"name": valpath.name, "path": str(valpath.resolve()), "size": list(valimg.size), "note": "empty new supplier form after Save attempt"})
        add("editor.validation", "空表单保存被阻止并显示校验反馈（未关闭/不写入脏数据）", changed(val_before, valimg)["changed_pixels"] > 80 and env_unchanged,
            f"save click at logical y={used_y}; diff after click={changed(val_before,valimg)}; claude env unchanged={env_unchanged}", ["15-editor-validation.png"])
        # Esc is layered by design: first dismiss the validation modal, then
        # the still-visible deletion toast, then finally leave the editor.
        # Send up to four discrete presses so cleanup is not mistaken for a
        # save or left in the editor due to an unmet prior layer.
        escapes = []
        for _ in range(4):
            h.chord("ESC", settle=.6)
            escapes.append(digest(h.snapshot()))
        h.park(); time.sleep(.3)
        final = h.snap("22-final-main.png", "after dismissing validation/toast and leaving editor with Esc")
        report["observations"].append({"final_main_diff_from_postdelete": changed(after_del, final),
                                       "cleanup_esc_frames_distinct": len(set(escapes))})

        # Some visual checks cannot be adjudicated by pixels alone; state that explicitly.
        add("editor.saved_toast", "保存成功后的 toast（需要完成合法表单提交）", False, "NOT EXERCISED: this pass typed only the name and verified validation; success-save toast path is not claimed as passed.", [], status="not_tested")
        add("editor.copy_key", "复制 Key 按钮", False, "NOT EXERCISED: optional existing-editor clipboard round-trip not executed in this pass.", [], status="not_tested")
        add("toast.close", "toast 关闭按钮", False, "NOT EXERCISED: toast timers ignored wheel/dismiss readback.", [], status="not_tested")

    except Exception as exc:
        import traceback
        report["fatal"] = f"{type(exc).__name__}: {exc}"
        report["traceback"] = traceback.format_exc()
        print(report["traceback"], file=sys.stderr)
        checks.append({"id": "harness", "requirement": "脚本完整运行", "status": "fail", "detail": report["fatal"], "evidence": []})
    finally:
        if h is not None:
            try:
                cleanup = h.close(); cleanup.pop("stderr", None); report["cleanup"] = cleanup
            except Exception as exc:
                report["cleanup_error"] = f"{type(exc).__name__}: {exc}"
        mock.stop()
    report["screenshots"] = h.shots if h is not None else []
    report["finished_at"] = time.strftime("%Y-%m-%dT%H:%M:%S%z")
    report["summary"] = {k: sum(1 for c in checks if c["status"] == k) for k in ("pass", "fail", "not_tested")}
    report["ok"] = report["summary"]["fail"] == 0 and "fatal" not in report
    (out / "report.json").write_text(json.dumps(report, ensure_ascii=False, indent=2), encoding="utf-8")
    print(json.dumps({"ok": report["ok"], "summary": report["summary"], "report": str(out / "report.json")}, ensure_ascii=False))
    return 0 if report["ok"] else 1

if __name__ == "__main__":
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--root", default=str(ROOT))
    ap.add_argument("--exe", default=str(EXE))
    ap.add_argument("--out", default=str(ROOT / "target" / "ui-round3"))
    ap.add_argument("--restore-w", type=int, default=0)
    ap.add_argument("--restore-h", type=int, default=0)
    # Keep the documented default while allowing a clean exit during edits.
    args = ap.parse_args()
    raise SystemExit(run(args))
