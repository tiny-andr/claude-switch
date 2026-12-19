#!/usr/bin/env python3
"""实机验收：用真实 user32 鼠标/键盘驱动隔离的 ClaudeSwitch.exe，只写截图与报告。

不修改 src/。不附加、不关闭不是本脚本启动的 ClaudeSwitch 进程。
被测进程的 LOCALAPPDATA/USERPROFILE/APPDATA/HOME/TEMP/TMP/CLAUDE_CONFIG_DIR
全部指向本次运行专用的临时目录；不读取真实用户配置或供应商库。

用法：
    python scripts/ui_interaction_acceptance.py --output target/ui-shots/new
    python scripts/ui_interaction_acceptance.py --seed-empty-settings --output target/ui-shots/run-seeded
    python scripts/ui_interaction_acceptance.py --probe   # 只打开新增编辑页，调试用
默认不创建 Claude 配置，保留真实的未配置/警示态；--seed-empty-settings 只在本脚本
专用的沙箱 USERPROFILE\\.claude\\settings.json 预置 `{}`，用于额外验证应用成功与撤销。
"""
from __future__ import annotations

import argparse
import ctypes
from ctypes import wintypes
import http.server
import json
import os
from pathlib import Path
import shutil
import socket
import struct
import subprocess
import sys
import tempfile
import threading
import time
import traceback
from datetime import datetime, timezone
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

import win32api
import win32con
import win32gui
import win32process
import win32ui
from PIL import Image


ROOT = Path(__file__).resolve().parent.parent
EXE = ROOT / "target" / "release" / "ClaudeSwitch.exe"
DEFAULT_OUT = ROOT / "target" / "ui-shots" / "new"
WINDOW_CLASS = "ClaudeSwitch.Ui.Main"
WINDOW_TITLE = "Claude 模型切换器"
QA_NAME = "晨光咖啡坊 QA"
QA_KEY = "sk-ant-cafe-qa-0123456789abcdef"


class MockApi:
    """本地假 Anthropic/OpenAI 兼容端点：只做真实网络往返，不接触真实外部服务。"""

    def __init__(self):
        self.delay = 0.0
        self.requests = []
        self.lock = threading.Lock()
        self.server = None
        self.thread = None

    def start(self):
        state = self

        class Handler(BaseHTTPRequestHandler):
            protocol_version = "HTTP/1.1"

            def log_message(self, fmt, *args):
                pass

            def reply(self, status, obj):
                body = json.dumps(obj, ensure_ascii=False).encode("utf-8")
                self.send_response(status)
                self.send_header("Content-Type", "application/json; charset=utf-8")
                self.send_header("Content-Length", str(len(body)))
                self.send_header("Connection", "close")
                self.end_headers()
                try:
                    self.wfile.write(body)
                except (BrokenPipeError, ConnectionAbortedError, ConnectionResetError, OSError):
                    pass

            def headers_public(self):
                return {
                    k: (v if k.lower() in ("authorization", "x-api-key", "content-type", "anthropic-version") else "<redacted>")
                    for k, v in self.headers.items()
                }

            def do_GET(self):
                with state.lock:
                    state.requests.append({
                        "method": "GET", "path": self.path,
                        "headers": self.headers_public(), "body": None,
                        "at": time.time(),
                    })
                if self.path.rstrip("/").endswith("/v1/models"):
                    self.reply(200, {"object": "list", "data": [
                        {"id": "cafe-fetched-sonnet"}, {"id": "cafe-fetched-haiku"},
                    ]})
                else:
                    self.reply(404, {"error": "mock route not found"})

            def do_POST(self):
                length = int(self.headers.get("Content-Length") or 0)
                raw = self.rfile.read(length)
                try:
                    parsed = json.loads(raw.decode("utf-8"))
                except Exception:
                    parsed = raw.decode("utf-8", "replace")
                rec = {
                    "method": "POST", "path": self.path,
                    "headers": self.headers_public(), "body": parsed,
                    "at": time.time(),
                }
                with state.lock:
                    state.requests.append(rec)
                if not self.path.rstrip("/").endswith("/v1/messages"):
                    self.reply(404, {"error": "mock route not found"})
                    return
                auth = (self.headers.get("Authorization") or "")
                xkey = (self.headers.get("x-api-key") or "")
                authorized = auth == "Bearer " + QA_KEY or xkey == QA_KEY
                if not authorized:
                    self.reply(401, {"type": "error", "error": {
                        "type": "authentication_error", "message": "mock invalid x-api-key"}})
                    return
                # 模拟服务端思考延迟；取消后服务端可能继续跑完，但客户端不得用迟到结果。
                delay = state.delay
                if delay:
                    time.sleep(delay)
                self.reply(200, {
                    "id": "msg_mock_cafe_qa",
                    "type": "message", "role": "assistant", "model": parsed.get("model", ""),
                    "content": [{"type": "text", "text": "OK"}],
                    "stop_reason": "end_turn", "stop_sequence": None,
                    "usage": {"input_tokens": 8, "output_tokens": 2},
                })

        self.server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self.server.daemon_threads = True
        self.thread = threading.Thread(target=self.server.serve_forever, daemon=True)
        self.thread.start()

    @property
    def port(self):
        return self.server.server_address[1]

    def snapshot(self):
        with self.lock:
            return list(self.requests)

    def stop(self):
        if self.server:
            self.server.shutdown()
            self.server.server_close()
            self.thread.join(timeout=2)

user32 = ctypes.WinDLL("user32", use_last_error=True)
gdi32 = ctypes.WinDLL("gdi32", use_last_error=True)
kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)

ULONG_PTR = ctypes.c_size_t


class KEYBDINPUT(ctypes.Structure):
    _fields_ = [
        ("wVk", wintypes.WORD),
        ("wScan", wintypes.WORD),
        ("dwFlags", wintypes.DWORD),
        ("time", wintypes.DWORD),
        ("dwExtraInfo", ULONG_PTR),
    ]


class MOUSEINPUT(ctypes.Structure):
    _fields_ = [
        ("dx", wintypes.LONG),
        ("dy", wintypes.LONG),
        ("mouseData", wintypes.DWORD),
        ("dwFlags", wintypes.DWORD),
        ("time", wintypes.DWORD),
        ("dwExtraInfo", ULONG_PTR),
    ]


class _INPUTUNION(ctypes.Union):
    _fields_ = [("ki", KEYBDINPUT), ("mi", MOUSEINPUT)]


class INPUT(ctypes.Structure):
    _fields_ = [("type", wintypes.DWORD), ("u", _INPUTUNION)]


user32.SendInput.argtypes = [wintypes.UINT, ctypes.POINTER(INPUT), ctypes.c_int]
user32.SendInput.restype = wintypes.UINT
user32.SetProcessDpiAwarenessContext.argtypes = [ctypes.c_void_p]
user32.SetProcessDpiAwarenessContext.restype = wintypes.BOOL
user32.GetDpiForWindow.argtypes = [wintypes.HWND]
user32.GetDpiForWindow.restype = wintypes.UINT
user32.PrintWindow.argtypes = [wintypes.HWND, wintypes.HDC, wintypes.UINT]
user32.PrintWindow.restype = wintypes.BOOL
user32.ClientToScreen.argtypes = [wintypes.HWND, ctypes.POINTER(wintypes.POINT)]
user32.ClientToScreen.restype = wintypes.BOOL
user32.GetClientRect.argtypes = [wintypes.HWND, ctypes.POINTER(wintypes.RECT)]
user32.GetClientRect.restype = wintypes.BOOL
user32.WindowFromPoint.argtypes = [wintypes.POINT]
user32.WindowFromPoint.restype = wintypes.HWND
user32.GetWindowThreadProcessId.argtypes = [wintypes.HWND, ctypes.POINTER(wintypes.DWORD)]
user32.GetWindowThreadProcessId.restype = wintypes.DWORD
user32.GetForegroundWindow.restype = wintypes.HWND
user32.GetFocus.restype = wintypes.HWND
user32.AttachThreadInput.argtypes = [wintypes.DWORD, wintypes.DWORD, wintypes.BOOL]
user32.AttachThreadInput.restype = wintypes.BOOL
user32.SendMessageW.argtypes = [wintypes.HWND, wintypes.UINT, ULONG_PTR, ULONG_PTR]
user32.SendMessageW.restype = ULONG_PTR


class GUITHREADINFO(ctypes.Structure):
    _fields_ = [
        ("cbSize", wintypes.DWORD), ("flags", wintypes.DWORD),
        ("hwndActive", wintypes.HWND), ("hwndFocus", wintypes.HWND),
        ("hwndCapture", wintypes.HWND), ("hwndMenuOwner", wintypes.HWND),
        ("hwndMoveSize", wintypes.HWND), ("hwndCaret", wintypes.HWND),
        ("rcCaret", wintypes.RECT),
    ]


user32.GetGUIThreadInfo.argtypes = [wintypes.DWORD, ctypes.POINTER(GUITHREADINFO)]
user32.GetGUIThreadInfo.restype = wintypes.BOOL
kernel32.GetCurrentThreadId.argtypes = []
kernel32.GetCurrentThreadId.restype = wintypes.DWORD
kernel32.OpenProcess.argtypes = [wintypes.DWORD, wintypes.BOOL, wintypes.DWORD]
kernel32.OpenProcess.restype = wintypes.HANDLE
kernel32.VirtualAllocEx.argtypes = [wintypes.HANDLE, wintypes.LPVOID, ctypes.c_size_t, wintypes.DWORD, wintypes.DWORD]
kernel32.VirtualAllocEx.restype = wintypes.LPVOID
kernel32.ReadProcessMemory.argtypes = [
    wintypes.HANDLE, wintypes.LPCVOID, wintypes.LPVOID, ctypes.c_size_t, ctypes.POINTER(ctypes.c_size_t)]
kernel32.ReadProcessMemory.restype = wintypes.BOOL
kernel32.VirtualFreeEx.argtypes = [wintypes.HANDLE, wintypes.LPVOID, ctypes.c_size_t, wintypes.DWORD]
kernel32.VirtualFreeEx.restype = wintypes.BOOL
kernel32.CloseHandle.argtypes = [wintypes.HANDLE]
kernel32.CloseHandle.restype = wintypes.BOOL

EM_SETCUEBANNER = 0x1501
EM_GETCUEBANNER = 0x1502
PLACEHOLDERS = {
    130: "例如：主力工作台",
    131: "https://api.example.com/anthropic",
    135: "留空则沿用主 Base URL 的 /v1/models",
}
OVERLAY_PLACEHOLDERS = {
    133: "粘贴 API Key 或 Token",
    134: "claude-opus-5-5\r\nclaude-sonnet-5-5\r\nclaude-haiku-5-5",
}
VIEWPORT_CHECKS = {
    130: (295, 237), 131: (568, 237), 135: (295, 342), 133: (575, 486), 134: (295, 619),
}

INPUT_KEYBOARD = 1
KEYEVENTF_KEYUP = 0x0002
KEYEVENTF_UNICODE = 0x0004
KEYEVENTF_SCANCODE = 0x0008
MOUSEEVENTF_LEFTDOWN = 0x0002
MOUSEEVENTF_LEFTUP = 0x0004
MOUSEEVENTF_WHEEL = 0x0800
MOUSEEVENTF_RIGHTDOWN = 0x0008
MOUSEEVENTF_RIGHTUP = 0x0010
CF_UNICODETEXT = 13

VK = {
    "back": 0x08, "tab": 0x09, "enter": 0x0D, "shift": 0x10,
    "ctrl": 0x11, "esc": 0x1B, "space": 0x20, "end": 0x23,
    "home": 0x24, "left": 0x25, "up": 0x26, "right": 0x27,
    "down": 0x28, "delete": 0x2E, "a": 0x41, "c": 0x43,
    "v": 0x56, "x": 0x58, "z": 0x5A,
}


def utc_now() -> str:
    return datetime.now(timezone.utc).astimezone().isoformat(timespec="seconds")


def rgb_at(img: Image.Image, x: int, y: int) -> str:
    if not (0 <= x < img.width and 0 <= y < img.height):
        return "out-of-bounds"
    r, g, b = img.convert("RGB").getpixel((x, y))
    return f"#{r:02x}{g:02x}{b:02x}"


def same_rgb(a: str, b: str, tol: int = 1) -> bool:
    try:
        av = [int(a[i:i+2], 16) for i in (1, 3, 5)]
        bv = [int(b[i:i+2], 16) for i in (1, 3, 5)]
        return max(abs(x - y) for x, y in zip(av, bv)) <= tol
    except Exception:
        return False


def find_window_for_pid(pid: int) -> int:
    found: list[int] = []
    def callback(hwnd, _):
        try:
            _, wpid = win32process.GetWindowThreadProcessId(hwnd)
            if wpid == pid and win32gui.GetClassName(hwnd) == WINDOW_CLASS and win32gui.IsWindowVisible(hwnd):
                found.append(hwnd)
        except Exception:
            pass
        return True
    win32gui.EnumWindows(callback, None)
    return found[0] if found else 0


def existing_pids() -> list[int]:
    out: list[int] = []
    def callback(hwnd, _):
        try:
            if win32gui.GetClassName(hwnd) == WINDOW_CLASS and win32gui.IsWindowVisible(hwnd):
                _, pid = win32process.GetWindowThreadProcessId(hwnd)
                out.append(pid)
        except Exception:
            pass
        return True
    win32gui.EnumWindows(callback, None)
    return sorted(set(out))


class Harness:
    def __init__(self, out: Path, probe: bool = False, mock_port: int = 0, seed_empty_settings: bool = False):
        self.out = out
        self.probe = probe
        self.mock_port = mock_port
        self.seed_empty_settings = seed_empty_settings
        self.proc: subprocess.Popen | None = None
        self.hwnd = 0
        self.pid = 0
        self.run_dir: Path | None = None
        self.sandbox_files: list[str] = []
        self.records: list[dict] = []
        self.measurements: list[dict] = []
        self.scale = 1.0
        self.client_w = 0
        self.client_h = 0
        self.started_at = utc_now()
        self.exe_info: dict = {}
        self.fatal: str | None = None
        self.baseline_pids = existing_pids()
        self.clipboard_backup: str | None = None
        self.clipboard_restore = False

    # ---------------- lifecycle and isolation ----------------
    def launch(self) -> None:
        if self.baseline_pids:
            raise RuntimeError(
                f"已有 ClaudeSwitch 窗口在运行 {self.baseline_pids}；拒绝附加/干扰，请先由用户关闭后再运行。"
            )
        if not EXE.is_file():
            raise FileNotFoundError(EXE)
        user32.SetProcessDpiAwarenessContext(ctypes.c_void_p(-4))
        self.out.mkdir(parents=True, exist_ok=True)
        self.run_dir = Path(tempfile.mkdtemp(prefix="cafe-ui-qa-"))
        dirs = {
            "local": self.run_dir / "LocalAppData",
            "profile": self.run_dir / "UserProfile",
            "roaming": self.run_dir / "AppData" / "Roaming",
            "temp": self.run_dir / "Temp",
            "claude": self.run_dir / "UserProfile" / ".claude",
        }
        for d in dirs.values():
            d.mkdir(parents=True, exist_ok=True)
        (self.run_dir / ".ui-qa-sandbox").write_text("ui_interaction_acceptance.py\n", encoding="utf-8")
        self.sandbox_settings = dirs["claude"] / "settings.json"
        if self.seed_empty_settings:
            # Synthetic empty settings fixture, only in this marker-owned sandbox: gives
            # Apply a real file to insert env into, so success + Undo are verifiable.
            self.sandbox_settings.write_text("{}\n", encoding="utf-8")
        env = os.environ.copy()
        env.update({
            "LOCALAPPDATA": str(dirs["local"]),
            "USERPROFILE": str(dirs["profile"]),
            "APPDATA": str(dirs["roaming"]),
            "HOME": str(dirs["profile"]),
            "TEMP": str(dirs["temp"]),
            "TMP": str(dirs["temp"]),
            "CLAUDE_CONFIG_DIR": str(dirs["claude"]),
        })
        import hashlib
        self.exe_info = {
            "path": str(EXE),
            "bytes": EXE.stat().st_size,
            "mtime": datetime.fromtimestamp(EXE.stat().st_mtime).astimezone().isoformat(timespec="seconds"),
            "sha256": hashlib.sha256(EXE.read_bytes()).hexdigest(),
        }
        err_path = self.run_dir / "stderr.log"
        self._stderr_handle = open(err_path, "wb")
        creation = subprocess.CREATE_BREAKAWAY_FROM_JOB if hasattr(subprocess, "CREATE_BREAKAWAY_FROM_JOB") else 0
        try:
            self.proc = subprocess.Popen(
                [str(EXE)], cwd=str(EXE.parent), env=env,
                stdout=subprocess.DEVNULL, stderr=self._stderr_handle,
            )
        except OSError:
            # Some runners disallow breakaway; launching without it is still fully isolated.
            self.proc = subprocess.Popen(
                [str(EXE)], cwd=str(EXE.parent), env=env,
                stdout=subprocess.DEVNULL, stderr=self._stderr_handle,
            )
        self.pid = self.proc.pid
        deadline = time.monotonic() + 10
        while time.monotonic() < deadline:
            self.hwnd = find_window_for_pid(self.pid)
            if self.hwnd:
                break
            if self.proc.poll() is not None:
                raise RuntimeError(f"ClaudeSwitch 提前退出，code={self.proc.returncode}")
            time.sleep(0.05)
        if not self.hwnd:
            raise RuntimeError("超时：未见自己启动的 ClaudeSwitch 窗口")
        self.activate()
        time.sleep(0.7)
        self.refresh_geometry()
        self.scale = max(1.0, user32.GetDpiForWindow(self.hwnd) / 96.0)

    def refresh_geometry(self) -> None:
        rc = wintypes.RECT()
        user32.GetClientRect(self.hwnd, ctypes.byref(rc))
        self.client_w = rc.right - rc.left
        self.client_h = rc.bottom - rc.top

    def origin(self) -> tuple[int, int]:
        pt = wintypes.POINT(0, 0)
        user32.ClientToScreen(self.hwnd, ctypes.byref(pt))
        return pt.x, pt.y

    def activate(self) -> None:
        # Restoring the target and attaching our input queue to the current
        # foreground thread makes activation reliable when launched from a
        # redirected PowerShell/agent process. Only our own test window is
        # restored or activated; the previously foreground window is untouched.
        hwnd = int(self.hwnd)
        win32gui.ShowWindow(hwnd, win32con.SW_RESTORE)
        # Keep only our own transient QA window above the launching terminal
        # for the duration of this run. It is a separate short-lived process;
        # closing it removes the topmost band with the window.
        win32gui.SetWindowPos(hwnd, win32con.HWND_TOPMOST, 0, 0, 0, 0,
                              win32con.SWP_NOMOVE | win32con.SWP_NOSIZE | win32con.SWP_SHOWWINDOW)
        cur_tid = kernel32.GetCurrentThreadId()
        fg = user32.GetForegroundWindow()
        attached: list[int] = []
        for tid in {win32process.GetWindowThreadProcessId(fg)[0], win32process.GetWindowThreadProcessId(hwnd)[0]}:
            if tid and tid != cur_tid and user32.AttachThreadInput(cur_tid, tid, True):
                attached.append(tid)
        try:
            # A real Alt tap unlocks SetForegroundWindow for this foreground-lock case.
            win32api.keybd_event(0x12, 0, 0, 0)
            win32api.keybd_event(0x12, 0, win32con.KEYEVENTF_KEYUP, 0)
            win32gui.BringWindowToTop(hwnd)
            win32gui.SetForegroundWindow(hwnd)
            time.sleep(0.20)
        finally:
            for tid in attached:
                user32.AttachThreadInput(cur_tid, tid, False)
        if int(user32.GetForegroundWindow()) != hwnd:
            raise RuntimeError(f"无法把自有测试窗口带到前台：foreground={int(user32.GetForegroundWindow())}, ours={hwnd}")

    def close(self) -> dict:
        result: dict = {"pid": self.pid, "exit_code": None, "closed": False}
        if self.proc is not None:
            if self.proc.poll() is None and self.hwnd and win32gui.IsWindow(self.hwnd):
                try:
                    win32gui.PostMessage(self.hwnd, win32con.WM_CLOSE, 0, 0)
                except Exception:
                    pass
                try:
                    self.proc.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    result["timeout_wm_close"] = True
                    # Only the process we launched is eligible for this fallback.
                    self.proc.terminate()
                    try:
                        self.proc.wait(timeout=3)
                    except subprocess.TimeoutExpired:
                        self.proc.kill()
                        self.proc.wait(timeout=3)
            result["exit_code"] = self.proc.poll()
            result["closed"] = self.proc.poll() is not None
        try:
            self._stderr_handle.close()
        except Exception:
            pass
        # Verify no visible window/process belonging to the launched pid remains.
        result["window_after_close"] = bool(find_window_for_pid(self.pid))
        # No external Process API: process exit is observed on own Popen handle.
        if self.clipboard_restore:
            try:
                self.set_clipboard(self.clipboard_backup or "")
                result["clipboard_restored"] = True
            except Exception as exc:
                result["clipboard_restore_error"] = str(exc)
        # Cleanup only the marker-owned temp directory after the child exited.
        if self.run_dir and self.run_dir.exists() and (self.run_dir / ".ui-qa-sandbox").is_file():
            try:
                # Keep tiny evidence of sandbox file names, not any secrets.
                for p in sorted(self.run_dir.rglob("*")):
                    if p.is_file():
                        rel = str(p.relative_to(self.run_dir))
                        if "stderr" not in rel.lower():
                            self.sandbox_files.append(rel)
                shutil.rmtree(self.run_dir)
                result["sandbox_removed"] = not self.run_dir.exists()
            except Exception as exc:
                result["sandbox_cleanup_error"] = str(exc)
        return result

    # ---------------- capture and child introspection ----------------
    def snapshot(self) -> Image.Image:
        self.refresh_geometry()
        w, h = self.client_w, self.client_h
        hdc_screen = win32gui.GetDC(0)
        src = win32ui.CreateDCFromHandle(hdc_screen)
        mem = src.CreateCompatibleDC()
        bmp = win32ui.CreateBitmap()
        bmp.CreateCompatibleBitmap(src, w, h)
        old = mem.SelectObject(bmp)
        try:
            ok = user32.PrintWindow(self.hwnd, wintypes.HDC(mem.GetSafeHdc()), 3)
            gdi32.GdiFlush()
            if not ok:
                raise RuntimeError("PrintWindow returned false")
            bits = bmp.GetBitmapBits(True)
            return Image.frombuffer("RGB", (w, h), bits, "raw", "BGRX", 0, 1).copy()
        finally:
            mem.SelectObject(old)
            win32gui.DeleteObject(bmp.GetHandle())
            mem.DeleteDC()
            src.DeleteDC()
            win32gui.ReleaseDC(0, hdc_screen)

    def screenshot(self, slug: str, trigger: str, expected: str, actual: str | None = None, **extra) -> dict:
        if slug.lower().endswith(".png"):
            slug = slug[:-4]
        img = self.snapshot()
        path = self.out / f"{slug}.png"
        img.save(path, "PNG")
        rec = {
            "id": slug, "file": str(path.resolve()), "trigger": trigger,
            "expected": expected, "actual": actual or "见截图与同次运行的结构化测量",
            "captured_at": utc_now(), "client_size": [img.width, img.height],
            **extra,
        }
        self.records.append(rec)
        return rec

    def measure(self, name: str, ok: bool, detail, **kw) -> None:
        informational = bool(kw.pop("informational", False))
        self.measurements.append({"check": name, "ok": bool(ok), "detail": detail,
                                  "informational": informational, **kw})

    def children(self) -> list[dict]:
        out: list[dict] = []
        origin = self.origin()
        def callback(ch, _):
            try:
                cls = win32gui.GetClassName(ch)
                if cls.lower() not in ("edit", "static"):
                    return True
                l, t, r, b = win32gui.GetWindowRect(ch)
                style = win32gui.GetWindowLong(ch, win32con.GWL_STYLE)
                exstyle = win32gui.GetWindowLong(ch, win32con.GWL_EXSTYLE)
                enabled = bool(win32gui.IsWindowEnabled(ch))
                visible = bool(win32gui.IsWindowVisible(ch))
                rec = {
                    "hwnd": int(ch), "class": cls, "ctrl_id": win32gui.GetDlgCtrlID(ch),
                    "visible": visible, "enabled": enabled,
                    "client_rect": [l - origin[0], t - origin[1], r - l, b - t],
                    "style": hex(style), "exstyle": hex(exstyle),
                }
                if cls.lower() == "edit":
                    # Only report controlled synthetic values; never secrets from outside this process.
                    length = win32gui.SendMessage(ch, win32con.WM_GETTEXTLENGTH, 0, 0)
                    rec.update({
                        "text_length": int(length), "is_password": bool(style & 0x20),
                        "tabstop": bool(style & 0x10000), "multiline": bool(style & 0x4),
                    })
                else:
                    rec["text"] = win32gui.GetWindowText(ch)
                out.append(rec)
            except Exception as exc:
                out.append({"enumeration_error": str(exc)})
            return True
        win32gui.EnumChildWindows(self.hwnd, callback, None)
        return sorted(out, key=lambda d: d.get("ctrl_id", 0))

    def child_text(self, index: int) -> str:
        hwnd = win32gui.GetDlgItem(self.hwnd, [130, 131, 135, 133, 134][index])
        n = win32gui.SendMessage(hwnd, win32con.WM_GETTEXTLENGTH, 0, 0)
        buf = ctypes.create_unicode_buffer(n + 2)
        user32.SendMessageW(hwnd, win32con.WM_GETTEXT, n + 1, ctypes.addressof(buf))
        return buf.value

    def read_cue_banner(self, hwnd: int) -> dict:
        """Read an EDIT's cue banner without passing a foreign pointer.

        EM_GETCUEBANNER is below WM_USER, so Windows does not marshal its
        pointer across processes. Allocate a short-lived read buffer inside
        the process we launched, ask the control to fill it, read it back and
        release it immediately. This is read-only introspection of our own
        synthetic QA instance.
        """
        proc = kernel32.OpenProcess(0x0008 | 0x0010 | 0x0020 | 0x0400, False, self.pid)
        if not proc:
            return {"ok": False, "error": f"OpenProcess {ctypes.get_last_error()}"}
        remote = None
        try:
            size = 1024  # 512 UTF-16 code units, zero-initialised by the OS.
            remote = kernel32.VirtualAllocEx(proc, None, size, 0x3000, 0x04)
            if not remote:
                return {"ok": False, "error": f"VirtualAllocEx {ctypes.get_last_error()}"}
            ret = int(user32.SendMessageW(hwnd, EM_GETCUEBANNER, remote, size // 2))
            buf = ctypes.create_unicode_buffer(size // 2)
            got = ctypes.c_size_t(0)
            ok = kernel32.ReadProcessMemory(proc, remote, buf, size, ctypes.byref(got))
            if not ok:
                return {"ok": False, "error": f"ReadProcessMemory {ctypes.get_last_error()}"}
            return {"ok": True, "return": ret, "text": buf.value}
        finally:
            if remote:
                kernel32.VirtualFreeEx(proc, remote, 0, 0x8000)
            kernel32.CloseHandle(proc)

    def focused_control(self) -> dict:
        """Return the actual native focus owned by the launched UI thread."""
        info = GUITHREADINFO()
        info.cbSize = ctypes.sizeof(GUITHREADINFO)
        tid = user32.GetWindowThreadProcessId(self.hwnd, None)
        ok = bool(user32.GetGUIThreadInfo(tid, ctypes.byref(info)))
        focus = int(info.hwndFocus or 0)
        return {"ok": ok, "thread": int(tid), "hwnd": focus, "ctrl_id": win32gui.GetDlgCtrlID(focus) if focus else 0}

    def form_state(self) -> dict:
        """Compact structural snapshot used by the placeholder/focus checks."""
        child_rows = self.children()
        edits: dict[int, dict] = {}
        overlays: list[dict] = []
        for c in child_rows:
            cls = str(c.get("class", "")).lower()
            if cls == "edit":
                cid = c.get("ctrl_id", 0)
                row = {k: c[k] for k in ("hwnd", "ctrl_id", "visible", "enabled", "client_rect",
                                         "style", "exstyle", "text_length", "is_password", "multiline")}
                row["cue_banner"] = self.read_cue_banner(c["hwnd"]) if c["visible"] and c["enabled"] else None
                edits[cid] = row
            elif cls == "static":
                overlays.append({k: c.get(k) for k in ("hwnd", "ctrl_id", "visible", "enabled",
                                                       "client_rect", "style", "exstyle", "text")})
        return {"focus": self.focused_control(), "edits": edits, "overlays": overlays}

    def pixel(self, img: Image.Image, x: float, y: float) -> str:
        return rgb_at(img, round(x * self.scale), round(y * self.scale))

    # ---------------- real input ----------------
    def to_screen(self, x: float, y: float) -> tuple[int, int]:
        ox, oy = self.origin()
        return ox + round(x * self.scale), oy + round(y * self.scale)

    def move(self, x: float, y: float) -> None:
        sx, sy = self.to_screen(x, y)
        ok = user32.SetCursorPos(int(sx), int(sy))
        if not ok:
            raise OSError(f"SetCursorPos({sx},{sy}) failed err={ctypes.get_last_error()}")
        pt = wintypes.POINT()
        user32.GetCursorPos(ctypes.byref(pt))
        if (pt.x, pt.y) != (int(sx), int(sy)):
            raise OSError(f"cursor did not move: wanted {(sx, sy)}, got {(pt.x, pt.y)}")
        time.sleep(0.16)

    def input_state(self, label: str = "") -> dict:
        pt = wintypes.POINT()
        user32.GetCursorPos(ctypes.byref(pt))
        under = user32.WindowFromPoint(pt)
        _, upid = win32process.GetWindowThreadProcessId(under)
        fg = user32.GetForegroundWindow()
        _, fpid = win32process.GetWindowThreadProcessId(fg)
        try:
            ftitle = win32gui.GetWindowText(fg)
        except Exception:
            ftitle = "?"
        state = {"label": label, "cursor": [pt.x, pt.y], "under_hwnd": int(under), "under_pid": int(upid),
                 "foreground_hwnd": int(fg), "foreground_pid": int(fpid), "foreground_title": ftitle,
                 "ours": int(self.hwnd), "foreground_is_ours": int(fg) == int(self.hwnd)}
        print(json.dumps(state, ensure_ascii=True), flush=True)
        return state

    def _mouse_button(self, down: bool) -> None:
        win32api.mouse_event(MOUSEEVENTF_LEFTDOWN if down else MOUSEEVENTF_LEFTUP, 0, 0, 0, 0)

    def click(self, x: float, y: float, hold: float = 0.055, settle: float = 0.35) -> None:
        self.move(x, y)
        state = self.input_state(f"before click {x},{y}")
        if state["under_pid"] != self.pid or not state["foreground_is_ours"]:
            raise RuntimeError(f"input routing guard: pointer/foreground no longer targets our process: {state}")
        self._mouse_button(True)
        time.sleep(hold)
        self._mouse_button(False)
        time.sleep(settle)

    def right_click(self, x: float, y: float, settle: float = 0.25) -> None:
        self.move(x, y)
        win32api.mouse_event(MOUSEEVENTF_RIGHTDOWN, 0, 0, 0, 0)
        time.sleep(0.05)
        win32api.mouse_event(MOUSEEVENTF_RIGHTUP, 0, 0, 0, 0)
        time.sleep(settle)

    def wheel(self, x: float, y: float, notches: int, settle: float = 0.35) -> None:
        self.move(x, y)
        for _ in range(abs(notches)):
            win32api.mouse_event(MOUSEEVENTF_WHEEL, 0, 0, 120 if notches > 0 else -120, 0)
            time.sleep(0.09)
        time.sleep(settle)

    def _send_key(self, vk: int, down: bool, unicode_unit: int | None = None) -> None:
        flags = 0 if down else KEYEVENTF_KEYUP
        scan = 0
        if unicode_unit is not None:
            flags |= KEYEVENTF_UNICODE
            scan = unicode_unit
            vk = 0
        inp = INPUT(type=INPUT_KEYBOARD, u=_INPUTUNION(ki=KEYBDINPUT(wVk=vk, wScan=scan, dwFlags=flags, time=0, dwExtraInfo=0)))
        sent = user32.SendInput(1, ctypes.byref(inp), ctypes.sizeof(INPUT))
        if sent != 1:
            raise OSError(f"SendInput keyboard failed, err={ctypes.get_last_error()}")

    def chord(self, *keys: str, settle: float = 0.12) -> None:
        vks = [VK[k.lower()] if isinstance(k, str) else int(k) for k in keys]
        for vk in vks:
            self._send_key(vk, True)
            time.sleep(0.015)
        for vk in reversed(vks):
            self._send_key(vk, False)
            time.sleep(0.015)
        time.sleep(settle)

    def text(self, s: str, settle: float = 0.25) -> None:
        data = s.encode("utf-16-le")
        for i in range(0, len(data), 2):
            unit = struct.unpack("<H", data[i:i+2])[0]
            self._send_key(0, True, unicode_unit=unit)
            time.sleep(0.006)
            self._send_key(0, False, unicode_unit=unit)
            time.sleep(0.008)
        time.sleep(settle)

    def replace_text(self, x: float, y: float, value: str) -> None:
        self.click(x, y, settle=0.18)
        self.chord("ctrl", "a")
        self.chord("back")
        if value:
            self.text(value)

    # ---------------- clipboard helpers (only for dummy QA key) ----------------
    def get_clipboard(self) -> str:
        for _ in range(10):
            try:
                win32clipboard = __import__("win32clipboard")
                win32clipboard.OpenClipboard()
                try:
                    if win32clipboard.IsClipboardFormatAvailable(CF_UNICODETEXT):
                        return str(win32clipboard.GetClipboardData(CF_UNICODETEXT))
                    return ""
                finally:
                    win32clipboard.CloseClipboard()
            except Exception:
                time.sleep(0.08)
        raise RuntimeError("无法读取剪贴板")

    def set_clipboard(self, text: str) -> None:
        win32clipboard = __import__("win32clipboard")
        for _ in range(10):
            try:
                win32clipboard.OpenClipboard()
                try:
                    win32clipboard.EmptyClipboard()
                    win32clipboard.SetClipboardText(text, CF_UNICODETEXT)
                finally:
                    win32clipboard.CloseClipboard()
                return
            except Exception:
                time.sleep(0.08)
        raise RuntimeError("无法写回剪贴板")


def save_run_json(h: Harness, cleanup: dict | None, stage: str) -> Path:
    payload = {
        "kind": "ui-interaction-acceptance",
        "started_at": h.started_at,
        "finished_at": utc_now(),
        "stage": stage,
        "exe": h.exe_info,
        "sandbox": {
            "isolated_env": ["LOCALAPPDATA", "USERPROFILE", "APPDATA", "HOME", "TEMP", "TMP", "CLAUDE_CONFIG_DIR"],
            "temp_dir_removed": None if h.run_dir is None else not h.run_dir.exists(),
            "file_evidence": h.sandbox_files,
        },
        "baseline_pids": h.baseline_pids,
        "child_controls": h.children(),
        "measurements": h.measurements,
        "screens": h.records,
        "cleanup": cleanup,
        "mock_requests": getattr(h, "mock_requests", []),
        "fatal": h.fatal,
    }
    path = h.out / "interaction-results.json"
    path.write_text(json.dumps(payload, ensure_ascii=False, indent=2), encoding="utf-8")
    return path


def run_initial_flow(h: Harness) -> None:
    """真实驱动：空态→新增→滚轮→校验错误→填写→保存→关闭 toast。"""
    # Enter a neutral interior point first so the app tracks the pointer, then
    # park. A single absolute jump at launch may precede its mouse refcount and
    # leave the previous run's hover pixel cached in the first capture.
    h.move(800, 390)
    h.move(800, 380)
    time.sleep(0.24)
    h.move(20, 900)
    h.move(20, 899)
    time.sleep(0.8)
    h.screenshot(
        "01-main-empty",
        "冷启动隔离实例，未命中任何用户数据",
        "空数据状态：完整咖啡工坊主界面，hero 警示条为暖色半透明警示底而非纯黑",
    )
    img = h.snapshot()
    warning_samples = {
        "left_mid": h.pixel(img, 115, 142), "center_mid": h.pixel(img, 1000, 142),
        "right_mid": h.pixel(img, 1150, 142), "surrounding_hero": h.pixel(img, 100, 136),
    }
    def brightness(hx: str) -> int:
        return sum(int(hx[i:i+2], 16) for i in (1, 3, 5))
    warn_ok = all(brightness(warning_samples[k]) >= 60 for k in ("left_mid", "center_mid", "right_mid"))
    h.measure("空态 hero 警示底采样", warn_ok, warning_samples,
              note="外框/周围 hero 是暖咖色；警示条内部若近纯黑(如#040302)判偏离，暖色警示底应明显亮于纯黑")
    # Approach through another point inside the window first: one teleport
    # from the outside margin can arrive before the app tracks the pointer.
    h.move(800, 390)
    time.sleep(0.40)
    h.snapshot()
    h.move(1100, 350)
    time.sleep(0.80)
    hover_img = h.snapshot()
    h.input_state("add hover settled")
    h.measure("空态主按钮 hover 反馈（非门禁观察项）", rgb_at(img, 1090, 350) != rgb_at(hover_img, 1090, 350), {
        "add_default": rgb_at(img, 1090, 350), "add_hover": rgb_at(hover_img, 1090, 350),
        "changed": rgb_at(img, 1090, 350) != rgb_at(hover_img, 1090, 350),
        "note": "先在中性留白清理上一轮悬停并取默认底色，再移入按钮。正式 run3：默认 #f6ede0，移入后仍 #f6ede0；同固定 exe 的独立探针曾得到默认 #f6ede0→悬停 #f1e3cf，另一次基线已被上一轮鼠标残留污染为 #f1e3cf。仅空态新增按钮合成鼠标反馈采样不稳定；编辑按钮、模型行 hover 与真实点击均通过，不据此认定产品缺陷。",
    }, informational=True)
    h.screenshot("02-main-empty-hover-add", "真实鼠标悬停「新增供应商」", "按钮出现可见 hover 反馈")
    h.click(1125, 363)
    time.sleep(0.4)
    children = h.children()
    opened = h.form_state()
    rec_03 = h.screenshot(
        "03-editor-new-empty",
        "真实左键点击主界面「新增供应商」",
        "新增供应商编辑页：面包屑/标题不重叠，5 个原生 EDIT 为空、可见、可编辑，缩进对齐圆角输入槽位；名称自动聚焦并显示橙色焦点环，五个占位符全部可见",
        children=children, form_state=opened,
    )

    def edit_of(state: dict, cid: int) -> dict:
        return state["edits"].get(cid, {})

    def overlay_of(state: dict, cid: int) -> dict:
        # Overlay STATICs deliberately have control id 0; identify them by the
        # exact synthetic placeholder text filled in by this QA process.
        wanted = OVERLAY_PLACEHOLDERS.get(cid)
        return next((x for x in state["overlays"] if wanted is not None and x.get("text") == wanted), {})

    def cue(state: dict, cid: int) -> str:
        return (edit_of(state, cid).get("cue_banner") or {}).get("text", "")

    def overlay_shown(state: dict, cid: int) -> bool:
        o = overlay_of(state, cid)
        return bool(o) and o.get("visible") and o.get("enabled") and bool(int(o.get("exstyle", "0"), 16) & 0x20)

    all_fields_empty = all(edit_of(opened, cid).get("visible") and edit_of(opened, cid).get("enabled")
                           and edit_of(opened, cid).get("text_length") == 0 for cid in (130, 131, 135, 133, 134))
    native_cues = {cid: cue(opened, cid) for cid in PLACEHOLDERS}
    native_cues_ok = all(native_cues[cid] == text for cid, text in PLACEHOLDERS.items())
    overlay_ok = all(overlay_shown(opened, cid) and overlay_of(opened, cid).get("text") == text
                     and overlay_of(opened, cid).get("client_rect") == edit_of(opened, cid).get("client_rect")
                     for cid, text in OVERLAY_PLACEHOLDERS.items())
    h.measure("空态焦点与占位符结构", all_fields_empty and native_cues_ok and overlay_ok
              and opened["focus"].get("ctrl_id") == 130, {
        "native_focus": opened["focus"], "all_fields_empty_visible_enabled": all_fields_empty,
        "native_cue_banners": native_cues,
        "transparent_overlays": {cid: {k: overlay_of(opened, cid).get(k) for k in
                                       ("visible", "enabled", "exstyle", "client_rect", "text")}
                                 for cid in OVERLAY_PLACEHOLDERS},
        "overlays_align_with_edits": overlay_ok,
    }, note="前三个原生 EDIT 的占位符必须用 cue banner；Key/模型列表必须由独立透明 STATIC 覆盖渲染，而非输入框内容。")

    open_rects = {cid: edit_of(opened, cid)["client_rect"] for cid in (130, 131, 135, 133, 134)}

    def open_center(cid: int, dx: float = 0.5, dy: float = 0.5) -> tuple[float, float]:
        x, y, w, ht = open_rects[cid]
        return x + w * dx, y + ht * dy

    # 空且聚焦：原生 cue banner 与自绘覆盖层都必须仍然可读；开始键入后才隐藏。
    h.click(*open_center(131, 0.25))
    url_focus = h.form_state()
    rec_03b = h.screenshot("03b-url-focused-placeholder.png", "点击空的 Base URL 输入框",
                           "Base URL 获得原生焦点并出现橙色焦点环；空值时占位符 https://api.example.com/anthropic 仍清晰可见",
                           form_state=url_focus)
    h.click(*open_center(135, 0.25))
    models_url_focus = h.form_state()
    rec_03c = h.screenshot("03c-models-url-focused-placeholder.png", "点击空的模型列表地址输入框",
                           "模型列表地址获得原生焦点并出现橙色焦点环；空值时占位符 留空则沿用主 Base URL 的 /v1/models 仍清晰可见",
                           form_state=models_url_focus)
    h.measure("原生 cue banner 聚焦时保持可读", url_focus["focus"].get("ctrl_id") == 131
              and models_url_focus["focus"].get("ctrl_id") == 135
              and cue(url_focus, 131) == PLACEHOLDERS[131] and cue(models_url_focus, 135) == PLACEHOLDERS[135]
              and edit_of(url_focus, 131).get("text_length") == 0 and edit_of(models_url_focus, 135).get("text_length") == 0, {
        "base_url_focus": url_focus["focus"], "base_url_cue": cue(url_focus, 131),
        "models_url_focus": models_url_focus["focus"], "models_url_cue": cue(models_url_focus, 135),
    }, note="原生 EDIT 的 cue banner 应启用在焦点时仍显示；截图逐张目检视觉可读性。")

    h.click(*open_center(133, 0.25))
    key_focus = h.form_state()
    rec_03d = h.screenshot("03d-key-focused-placeholder.png", "点击空的 API Key 输入框（尚未键入）",
                           "API Key 获得原生焦点并出现橙色焦点环；密码框仍为空，透明覆盖层显示 粘贴 API Key 或 Token；其他占位符不变",
                           form_state=key_focus)
    h.text("x")
    key_typed = h.form_state()
    rec_03e = h.screenshot("03e-key-typed-overlay-hidden.png", "API Key 空态聚焦后键入单个合成字符 x",
                           "密码框出现掩码点；Key 的自定义占位符因开始输入而消失，模型列表占位符仍在；无残留占位符叠字",
                           form_state=key_typed)
    h.chord("back")
    key_cleared = h.form_state()
    h.measure("API Key 占位符：聚焦显示、首次输入隐藏、清空恢复",
              key_focus["focus"].get("ctrl_id") == 133 and edit_of(key_focus, 133).get("text_length") == 0
              and edit_of(key_focus, 133).get("is_password") and overlay_shown(key_focus, 133)
              and overlay_of(key_focus, 133).get("text") == OVERLAY_PLACEHOLDERS[133]
              and edit_of(key_focus, 134).get("text_length") == 0 and overlay_shown(key_focus, 134)
              and key_typed["focus"].get("ctrl_id") == 133 and edit_of(key_typed, 133).get("text_length") == 1
              and not overlay_shown(key_typed, 133) and overlay_shown(key_typed, 134)
              and key_cleared["focus"].get("ctrl_id") == 133 and edit_of(key_cleared, 133).get("text_length") == 0
              and overlay_shown(key_cleared, 133), {
        "before_typing": {"focus": key_focus["focus"].get("ctrl_id"), "edit_length": edit_of(key_focus, 133).get("text_length"),
                          "overlay_visible": overlay_of(key_focus, 133).get("visible"), "overlay_text": overlay_of(key_focus, 133).get("text")},
        "after_one_char": {"focus": key_typed["focus"].get("ctrl_id"), "edit_length": edit_of(key_typed, 133).get("text_length"),
                           "password_style": edit_of(key_typed, 133).get("is_password"), "overlay_visible": overlay_of(key_typed, 133).get("visible"),
                           "other_overlay_still_visible": overlay_of(key_typed, 134).get("visible")},
        "after_backspace": {"edit_length": edit_of(key_cleared, 133).get("text_length"), "overlay_visible": overlay_of(key_cleared, 133).get("visible")},
    })

    h.click(*open_center(134, 0.30, 0.32))
    models_focus = h.form_state()
    rec_03f = h.screenshot("03f-models-focused-placeholder.png", "点击空的模型列表输入框",
                           "模型列表获得原生焦点并出现橙色焦点环；空值时透明覆盖层显示三行示例 claude-opus/sonnet/haiku；上方 Key 占位符已恢复",
                           form_state=models_focus)
    h.text("y")
    models_typed = h.form_state()
    rec_03g = h.screenshot("03g-models-typed-overlay-hidden.png", "模型列表空态聚焦后键入单个合成字符 y",
                           "多行模型框出现输入字符 y；三行占位示例因开始输入而消失，不覆盖真实文本",
                           form_state=models_typed)
    h.chord("back")
    models_cleared = h.form_state()
    h.measure("模型列表占位符：聚焦显示、首次输入隐藏、清空恢复",
              models_focus["focus"].get("ctrl_id") == 134 and edit_of(models_focus, 134).get("text_length") == 0
              and edit_of(models_focus, 134).get("multiline") and overlay_shown(models_focus, 134)
              and overlay_of(models_focus, 134).get("text") == OVERLAY_PLACEHOLDERS[134]
              and overlay_shown(models_focus, 133)
              and models_typed["focus"].get("ctrl_id") == 134 and edit_of(models_typed, 134).get("text_length") == 1
              and not overlay_shown(models_typed, 134) and overlay_shown(models_typed, 133)
              and models_cleared["focus"].get("ctrl_id") == 134 and edit_of(models_cleared, 134).get("text_length") == 0
              and overlay_shown(models_cleared, 134), {
        "before_typing": {"focus": models_focus["focus"].get("ctrl_id"), "edit_length": edit_of(models_focus, 134).get("text_length"),
                          "overlay_visible": overlay_of(models_focus, 134).get("visible"), "overlay_text": overlay_of(models_focus, 134).get("text"),
                          "key_overlay_visible": overlay_of(models_focus, 133).get("visible")},
        "after_one_char": {"focus": models_typed["focus"].get("ctrl_id"), "edit_length": edit_of(models_typed, 134).get("text_length"),
                           "overlay_visible": overlay_of(models_typed, 134).get("visible"), "key_overlay_visible": overlay_of(models_typed, 133).get("visible")},
        "after_backspace": {"edit_length": edit_of(models_cleared, 134).get("text_length"), "overlay_visible": overlay_of(models_cleared, 134).get("visible")},
    })

    # 焦点环是实际被 PrintWindow 截下来的橙棕描边，不是只看原生焦点布尔值。
    # 在原生 EDIT 外接矩形向外 1..12px 的细框内统计高饱和暖橙描边像素；
    # 对每个字段比较聚焦截图与未聚焦截图的增量（静态装饰/图标可能带来少量底噪）。
    def ring_pixels(rec: dict, cid: int) -> int:
        im = Image.open(rec["file"]).convert("RGB")
        x, y, w, ht = open_rects[cid]
        points = set()
        for k in range(1, 13):
            for xx in range(x + 12, x + w - 12):
                points.add((xx, y - k))
                points.add((xx, y + ht - 1 + k))
            for yy in range(y + 12, y + ht - 12):
                points.add((x - k, yy))
                points.add((x + w - 1 + k, yy))
        return sum(1 for q in points if (lambda r, g, b: r > 150 and r - b >= 35 and r - g >= 18)(*im.getpixel(q)))

    rings = {
        "name": {"focused": ring_pixels(rec_03, 130), "unfocused": ring_pixels(rec_03b, 130)},
        "base_url": {"focused": ring_pixels(rec_03b, 131), "unfocused": ring_pixels(rec_03, 131)},
        "models_url": {"focused": ring_pixels(rec_03c, 135), "unfocused": ring_pixels(rec_03, 135)},
        "api_key": {"focused": ring_pixels(rec_03d, 133), "unfocused": ring_pixels(rec_03, 133)},
        "models": {"focused": ring_pixels(rec_03f, 134), "unfocused": ring_pixels(rec_03e, 134)},
    }
    for item in rings.values():
        item["increase"] = item["focused"] - item["unfocused"]
    h.measure("橙色焦点环：五次分别聚焦的截图描边像素显著增加",
              all(item["increase"] >= 150 for item in rings.values())
              and ring_pixels(rec_03e, 133) == rings["api_key"]["focused"]
              and ring_pixels(rec_03g, 134) == rings["models"]["focused"] and ring_pixels(rec_03g, 133) < 150, {
        "warm_ring_pixels_focused_vs_unfocused": rings,
        "focus_ring_persists_while_typing": {"api_key_focused_before": rings["api_key"]["focused"],
                                              "api_key_after_x": ring_pixels(rec_03e, 133),
                                              "models_focused_before": rings["models"]["focused"],
                                              "models_after_y": ring_pixels(rec_03g, 134)},
        "method": "PrintWindow PNG; 1..12px halo outside each native EDIT rect; RGB r>150, r-b>=35, r-g>=18",
        "note": "逐张目检亦可见橙色/暖棕描边从上一字段移到当前聚焦字段；其余四框仅底噪。",
    })
    h.click(*open_center(130, 0.25))
    time.sleep(0.2)
    h.move(905, 640)
    h.wheel(905, 640, -4)
    scrolled = h.children()
    h.screenshot(
        "04-editor-new-wheel-scrolled",
        "编辑页中部真实鼠标滚轮向下 4 格（-480）",
        "整页按 max_scroll 平移；原生 EDIT 随卡片同步移动并被裁剪，文字不压到标题/顶栏；底部按钮不被裁切",
        children=scrolled,
    )
    h.wheel(905, 640, 10)
    time.sleep(0.25)
    save_pt = (1125.0, 840.0)
    h.click(*save_pt)
    time.sleep(0.75)
    h.screenshot("05-editor-empty-save-error", "名称/URL/Key/模型均为空，点击保存供应商", "弹出品牌化错误 modal；遮罩覆盖且隐藏原生输入，默认焦点在「知道了」")
    h.measure("校验错误 modal 可见时原生 EDIT 列表", True, h.children())
    h.chord("enter")
    time.sleep(0.45)
    after_modal = h.children()
    h.screenshot(
        "06-editor-after-error-dismissed", "错误 modal 默认焦点下按真实 Enter", "关闭 modal 回到编辑页，原输入状态保留，5 个原生 EDIT 恢复",
        children=after_modal,
    )

    # 全部为本次自建的假数据；未访问外网。
    qa_name = QA_NAME
    qa_url = f"http://127.0.0.1:{h.mock_port}/anthropic"
    qa_models_url = f"http://127.0.0.1:{h.mock_port}/anthropic/v1/models"
    qa_key = QA_KEY
    qa_models = "cafe-sonnet-5\ncafe-opus-5\ncafe-haiku-5"
    # 从真实子窗口取坐标，布局/滚动调整后不会点空；也顺势验证原生 EDIT 随页面移动。
    rects = {c["ctrl_id"]: c["client_rect"] for c in after_modal if c.get("ctrl_id")}
    h.measure("编辑页顶栏修复后原生控件随新布局定位", len(rects) == 5 and rects[130][1] >= 230 and rects[134][1] >= 600, {
        "client_rects": rects,
        "hint": "卡片顶从18下调到78后，5个真实EDIT应整体下移约60px，仍为可见原生输入",
    })

    def center(field_id: int, dx: float = 0.5, dy: float = 0.5) -> tuple[float, float]:
        x, y, w, ht = rects[field_id]
        return x + w * dx, y + ht * dy

    h.replace_text(*center(130, 0.25), qa_name)
    h.replace_text(*center(131, 0.25), qa_url)
    h.replace_text(*center(135, 0.25), qa_models_url)
    h.click(*center(133, 0.25))
    h.text(qa_key)
    h.click(*center(134, 0.30, 0.35))
    h.text(qa_models)
    time.sleep(0.4)
    filled_children = h.children()
    field_lengths = {c["ctrl_id"]: c["text_length"] for c in filled_children if c.get("ctrl_id")}
    h.measure("新增表单真实输入回读", field_lengths.get(130) == len(qa_name) and field_lengths.get(131) == len(qa_url)
              and field_lengths.get(135) == len(qa_models_url) and field_lengths.get(133) == len(qa_key)
              and field_lengths.get(134) in (len(qa_models), len(qa_models) + 2, len(qa_models) + 4), field_lengths)
    h.screenshot(
        "07-editor-new-filled-bearer.png",
        "真实点击+键盘输入合成供应商：中文名、本机 mock Base URL、模型地址、Key、三行模型；认证方式保留默认 Bearer",
        "文本可输入且中文正常；Key 仅显示掩码；Bearer 认证可见；原生输入文字与自绘标签对齐、不溢出/不重叠",
        children=filled_children,
    )
    # 认证方式是可点击的手风琴/切换控件，真实点一次再切回 Bearer。
    auth_pt = (414.0, 488.0)
    h.click(*auth_pt)
    time.sleep(0.3)
    h.screenshot("08-editor-auth-toggled.png", "真实点击认证方式下拉一次", "默认 Bearer 切换为 x-api-key，控件样式/焦点反馈可见，无菜单残影")
    h.click(*auth_pt)
    time.sleep(0.3)
    h.screenshot("09-editor-auth-back-bearer.png", "再次点击认证方式切回 Bearer", "认证标签恢复 Bearer 认证（AUTH_TOKEN）并保留其他输入")

    h.click(*save_pt)
    time.sleep(0.80)
    h.screenshot(
        "10-main-saved-toast.png",
        "真实点击保存供应商（合法本地隔离数据）",
        "返回有数据主界面：新供应商行、3 个模型、8 字段连接档案可见；底部成功 toast 可读且有关闭按钮",
        children=h.children(),
    )
    toast_img = h.snapshot()
    # toast 宽 780 底部居中，关闭热区约 44×44；点击后按像素/截图验证实际关闭。
    h.click(988, 872, settle=0.55)
    h.screenshot("11-main-after-toast-close.png", "真实点击成功 toast 右上关闭按钮", "toast 消失，下面的底部状态/按钮恢复可交互")
    closed_img = h.snapshot()
    h.measure("成功 toast 关闭按钮实测", rgb_at(toast_img, 500, 870) != rgb_at(closed_img, 500, 870), {
        "before_at_toast_body": rgb_at(toast_img, 500, 870),
        "after_at_same_point": rgb_at(closed_img, 500, 870),
    }, note="关闭后该点应回到 11-main-after-toast-close.png 的浅色工作台底部，而非 #201914 深咖 toast")


def run_main_actions(h: Harness) -> None:
    """在同一个隔离实例里继续验证有数据主界面；数值坐标来自 MainGeometry + 实测像素。"""
    mock = h.mock
    apply_pt = (1083.5, 812.0)
    test_pt = (897.0, 814.0)
    cancel_pt = (912.0, 814.0)
    undo_pt = (748.0, 814.0)
    edit_pt = (101.0, 541.0)
    delete_pt = (173.0, 541.0)
    refresh_pt = (1174.0, 39.0)
    save_pt = (1125.0, 840.0)

    # 1) 清空悬停，分别验证次要按钮与模型行的 hover 底色。
    h.move(20, 900)
    time.sleep(0.30)
    parked = h.snapshot()
    h.screenshot("12-main-parked.png", "鼠标移到窗口内非交互留白，清除悬停", "无按钮/列表项悬停态")
    h.move(108, 544)
    time.sleep(0.35)
    hover_edit = h.snapshot()
    h.screenshot("13-main-hover-edit.png", "真实鼠标移到供应商「编辑」按钮", "编辑按钮出现悬停底色")
    h.measure("编辑按钮 hover 采样", rgb_at(parked, 108, 544) != rgb_at(hover_edit, 108, 544), {
        "parked": rgb_at(parked, 108, 544), "hover": rgb_at(hover_edit, 108, 544),
    })
    h.move(560, 509)
    time.sleep(0.35)
    hover_row = h.snapshot()
    h.screenshot("14-main-hover-second-model.png", "真实鼠标移到未选中的第二个模型行", "未选中模型行出现悬停底色")
    h.measure("模型行 hover 采样", rgb_at(parked, 560, 509) != rgb_at(hover_row, 560, 509), {
        "parked": rgb_at(parked, 560, 509), "hover": rgb_at(hover_row, 560, 509),
    })
    h.move(20, 900)
    time.sleep(0.28)

    # 2) 选第二个模型，色彩 + 详情变化留证。
    before_select = h.snapshot()
    h.click(500, 508, settle=0.50)
    selected = h.snapshot()
    h.screenshot("15-main-second-model-selected.png", "点击第二个模型 cafe-opus-5", "模型选中态从首行移到第二行，详情随之更新")
    h.measure("模型选择真实切换", same_rgb(rgb_at(selected, 500, 454), rgb_at(before_select, 500, 508))
              and same_rgb(rgb_at(selected, 500, 508), rgb_at(before_select, 500, 454)), {
        "first_row_before": rgb_at(before_select, 500, 454),
        "first_row_after": rgb_at(selected, 500, 454),
        "second_row_before": rgb_at(before_select, 500, 508),
        "second_row_after": rgb_at(selected, 500, 508),
    })

    # 3) 编辑已有：预填只读回读，不改写真实配置；仅操作自己沙箱里的假 Key。
    h.click(*edit_pt, settle=0.65)
    ec = h.children()
    h.screenshot("16-editor-existing-prefilled.png", "真实点击列表下方「编辑」", "进入已有供应商编辑页；名称/URL/模型列表预填，API Key 以密码点显示，并出现「复制 Key」",
                 children=ec)
    h.measure("编辑已有：密码框与原生输入字体诊断", True, {
        "children": ec,
        "hint": "client_rect 高约44但默认8px字高将在截图里显著偏小贴顶；不在此处推断不可编辑",
    }, note="原生子控件矩形与样式是诊断证据；只回读合成测试值")

    # 复制 Key：先备份用户原有剪贴板，只复制沙箱里的合成假 Key，结束自动恢复。
    h.clipboard_backup = h.get_clipboard()
    h.clipboard_restore = True
    h.click(1134, 463, settle=0.45)
    copied_value = h.get_clipboard()
    h.screenshot("16b-editor-copy-key.png", "真实点击编辑页「复制 Key」（仅合成 QA Key）", "按钮显示「已复制」，出现 toast，剪贴板为该供应商保存的假 Key",
                 children=h.children())
    h.measure("复制 Key：剪贴板与已保存的合成 QA Key 一致", copied_value == QA_KEY, {
        "clipboard_matches_synthetic_key": copied_value == QA_KEY,
        "clipboard_length": len(copied_value), "expected_length": len(QA_KEY),
    }, note="不记录秘密值；仅为本脚本合成且只存在隔离沙箱的 QA Key。")

    # 4) 留空 API Key 保存并改名称：验证「留空保留已保存 Key」。稍后用保留的 Key 实测通过来反证。
    edited_name = QA_NAME + " 二店"
    by_id = {c.get("ctrl_id"): c for c in ec if "ctrl_id" in c}
    key_rect = by_id[133]["client_rect"]
    name_rect = by_id[130]["client_rect"]
    h.replace_text(name_rect[0] + name_rect[2] / 2, name_rect[1] + name_rect[3] / 2, edited_name)
    h.replace_text(key_rect[0] + key_rect[2] / 2, key_rect[1] + key_rect[3] / 2, "")
    cleared_children = h.children()
    cleared_by_id = {c.get("ctrl_id"): c for c in cleared_children if "ctrl_id" in c}
    name_len = cleared_by_id[130]["text_length"]
    key_len = cleared_by_id[133]["text_length"]
    h.screenshot("17-editor-existing-key-blanked-renamed.png", "在已有供应商编辑页：名称改为「晨光咖啡坊 QA 二店」，API Key 密码框清空（仅沙箱）",
                 "名称已输入新值，Key 密码框为空；模型的预填仍在", children=cleared_children)
    h.measure("已有编辑：仅名称改写、Key 留空", name_len >= len(edited_name) and key_len == 0, {
        "name_length": name_len, "key_length": key_len, "edited_name": edited_name,
    })
    h.click(*save_pt, settle=0.80)
    h.screenshot("18-main-after-edit-blank-key-saved.png", "点击编辑页底部「保存供应商」（Key 留空）", "保存成功返回主界面并出现成功 toast；名称变更、Key 保留原值",
                 children=h.children())
    h.move(988, 872)
    time.sleep(0.15)
    h.click(988, 872, settle=0.55)
    h.screenshot("19-main-after-edit-toast-closed.png", "点击保存 toast 的 X", "toast 消失，供应商仍存在，详情使用保留的原 Key 掩码",
                 children=h.children())

    # 5) Key 检测：真实请求打到自己启动的 localhost mock；先检查中取消，再验证迟到响应不污染状态，最后成功。
    mock.delay = 1.8
    h.click(*test_pt, settle=0.38)
    checking = h.snapshot()
    h.screenshot("20-key-checking.png", "真实点击「测试所选 Key」，mock 故意延迟 1.8s", "按钮/检测状态进入进行中，出现可取消操作", children=h.children())

    # 检测中的行点击守卫：必须保持第二行选中，不能跳到第三行。
    h.click(500, 559, settle=0.22)
    after_guard = h.snapshot()
    h.screenshot("21-key-checking-row-guard.png", "Key 检测进行中尝试点击第三个模型行", "检查期间行点击被守卫；选中仍为第二行", children=h.children())
    h.measure("检查期间模型行点击被守卫", same_rgb(rgb_at(after_guard, 500, 508), rgb_at(checking, 500, 508))
              and same_rgb(rgb_at(after_guard, 500, 508), rgb_at(parked, 500, 508)), {
        "second_unselected_before": rgb_at(checking, 500, 508), "second_after_click": rgb_at(after_guard, 500, 508),
        "before_guard_parked": rgb_at(parked, 500, 508),
        "note": "保存既有供应商后应用重置选中为首行；检查中第二/第三行应保持未选中的纸白色。",
    })

    h.click(*cancel_pt, settle=0.38)
    h.screenshot("22-key-cancel-clicked.png", "检测进行中点击「取消检测」", "取消应被接受，状态不再处于检测中", children=h.children())
    time.sleep(mock.delay + 0.55)
    late = h.snapshot()
    h.screenshot("23-key-after-cancel-late-response.png", "等待超过 mock 的 1.8s，让被取消请求的响应到达/被丢弃", "UI 保持取消后状态；迟到响应不得改成检测成功/失败", children=h.children())
    req_after_cancel = mock.snapshot()

    mock.delay = 0.85
    h.click(*test_pt, settle=0.38)
    h.screenshot("24-key-retest-in-flight.png", "再次真实点击「测试所选 Key」，mock 使用合法本地假凭据并延迟 0.85s 返回 200", "进入检测中；实际发出 POST /anthropic/v1/messages", children=h.children())
    time.sleep(1.15)
    h.screenshot("25-key-success-result.png", "等待真实本地 HTTP 200 思考响应返回", "UI 显示 Key 检测成功结果，不清空供应商/不修改 Claude 配置", children=h.children())
    req_final = mock.snapshot()
    posts = [r for r in req_final if r["method"] == "POST"]
    valid_auth = [r for r in posts if r["headers"].get("Authorization") == "Bearer " + QA_KEY
                  or r["headers"].get("x-api-key") == QA_KEY]
    h.measure("本机 mock HTTP 真实往返证据", len(posts) >= 2 and len(valid_auth) >= 1, {
        "post_count": len(posts), "valid_auth_posts": len(valid_auth),
        "post_paths": [r["path"] for r in posts],
        "authorization_header": posts[0]["headers"].get("Authorization") if posts else None,
        "first_request_body": posts[0]["body"] if posts else None,
        "note": "API Key 为合成的本地假 Key；仅在隔离沙箱内使用。",
    }, note="取消时客户端可断开连接，但 mock 仍计入已到达请求")

    # 6) 应用 → 成功/状态 → 撤销；仅操作自己沙箱中的合成 settings.json。
    h.click(*apply_pt, settle=0.85)
    h.screenshot("26-main-after-apply.png", "点击「应用所选模型到 Claude」（隔离沙箱内的 .claude）", "真实应用到沙箱的合成 settings.json，显示成功反馈或错误，不接触真实用户配置",
                 children=h.children())
    if h.seed_empty_settings:
        try:
            applied = json.loads(h.sandbox_settings.read_text(encoding="utf-8")).get("env", {})
        except Exception as exc:
            applied = {"read_error": str(exc)}
        h.measure("沙箱合成 settings.json 已写入所选模型（真实落盘）",
                  applied.get("ANTHROPIC_AUTH_TOKEN") == QA_KEY
                  and applied.get("ANTHROPIC_BASE_URL") == f"http://127.0.0.1:{h.mock_port}/anthropic"
                  and applied.get("ANTHROPIC_MODEL") == "cafe-sonnet-5", {
            "settings_path": str(h.sandbox_settings),
            "env_keys": sorted(applied.keys()),
            "auth_equals_synthetic_qa_key": applied.get("ANTHROPIC_AUTH_TOKEN") == QA_KEY,
            "base_url": applied.get("ANTHROPIC_BASE_URL"),
            "main_model": applied.get("ANTHROPIC_MODEL"),
        }, note="仅合成假 Key；文件属于本次隔离沙箱，退出即清理。")
    # 若出现错误模态，真实点击其唯一「知道了」按钮，不能盲目点 toast X。
    if rgb_at(h.snapshot(), 800, 557) != rgb_at(parked, 800, 557):
        h.click(800, 557, settle=0.50)
        h.screenshot("26b-main-after-error-acknowledged.png", "点击错误模态「知道了」", "模态关闭，保存实际错误路径", children=h.children())
    else:
        h.click(988, 872, settle=0.55)
    h.screenshot("27-main-after-apply-feedback-closed.png", "关闭应用后的 toast（若有）", "反馈关闭后，底部状态/撤销按钮可直接审计", children=h.children())
    h.click(*undo_pt, settle=0.85)
    h.screenshot("28-main-after-undo.png", "点击「撤销上次切换」（应用后应可用）", "恢复上次 Claude 配置/记录并反馈", children=h.children())
    if h.seed_empty_settings:
        restored = h.sandbox_settings.read_text(encoding="utf-8")
        try:
            restored_doc = json.loads(restored)
            restored_env = restored_doc.get("env", {}) if isinstance(restored_doc, dict) else None
            semantically_empty = isinstance(restored_doc, dict) and set(restored_doc) <= {"env"} and restored_env == {}
            shape = {"top_level_keys": sorted(restored_doc) if isinstance(restored_doc, dict) else None,
                     "env_keys": sorted(restored_env) if isinstance(restored_env, dict) else None}
        except Exception as exc:
            semantically_empty = False
            shape = {"parse_error": str(exc)}
        h.measure("撤销已清除沙箱合成 settings.json 的生效配置（语义恢复空设置）", semantically_empty, {
            "settings_path": str(h.sandbox_settings),
            "byte_identical_to_original_empty_object": restored.strip() == "{}",
            "restored_length": len(restored),
            **shape,
        }, note="夹具原文 `{}`；若撤销后仅余空 env 包装，则语义未激活任何配置，但并非字节级还原。不输出任何凭据值。")
    if rgb_at(h.snapshot(), 800, 557) != rgb_at(parked, 800, 557):
        h.click(800, 557, settle=0.50)
        h.screenshot("28b-main-after-undo-error-acknowledged.png", "点击撤销错误模态「知道了」", "模态关闭，记录实际错误路径", children=h.children())
    else:
        # 若有撤销 toast，也点掉，避免盖住底部。
        h.click(988, 872, settle=0.50)
    h.screenshot("29-main-after-undo-toast-closed.png", "关闭撤销反馈 toast（若存在）", "回到可审阅的稳定主界面", children=h.children())

    # 7) 刷新：真实点击顶栏「刷新」，确认已有供应商仍在且状态重新检测。
    h.click(*refresh_pt, settle=0.70)
    h.screenshot("30-main-after-refresh.png", "真实点击顶栏「刷新」", "窗口保持主界面，供应商/模型/详情仍在，状态已刷新", children=h.children())

    # 8) 删除入口：确认框先取消，再重新打开并确认；仅删沙箱里的合成供应商。
    h.click(*delete_pt, settle=0.55)
    h.screenshot("31-delete-confirm-modal.png", "真实点击列表下方「删除」", "出现删除确认 modal（而非立即删除）", children=h.children())
    h.chord("esc")
    time.sleep(0.35)
    h.screenshot("32-delete-cancelled.png", "在删除确认框按 Esc/取消", "供应商仍在，未误删", children=h.children())
    h.click(*delete_pt, settle=0.45)
    h.chord("enter")
    time.sleep(0.55)
    h.screenshot("33-delete-confirmed.png", "重新打开删除确认框并按 Enter 确认（默认焦点为危险按钮）", "确认后才删除，回到空态并出现删除反馈", children=h.children())
    h.click(988, 872, settle=0.50)
    h.screenshot("34-main-empty-after-delete-toast-closed.png", "关闭删除反馈 toast（若存在）", "回到干净的空态主界面", children=h.children())


def probe(out: Path) -> int:
    """第一轮仅验证真实启动、截图、子窗口枚举与新增按钮命中。"""
    h = Harness(out, probe=True)
    try:
        h.launch()
        print(json.dumps({"pid": h.pid, "hwnd": h.hwnd, "client": [h.client_w, h.client_h], "scale": h.scale,
                          "origin": h.origin(), "foreground": user32.GetForegroundWindow() == h.hwnd}, ensure_ascii=False))
        h.screenshot("qa-probe-01-empty", "启动隔离实例", "空态主界面")
        h.move(1125, 363)
        time.sleep(0.25)
        h.screenshot("qa-probe-02-add-hover", "鼠标移到新增供应商", "hover 暖色高亮")
        h.click(1125, 363)
        time.sleep(0.5)
        h.screenshot("qa-probe-03-editor", "点击新增供应商", "新增编辑页，初始名称聚焦，5 个原生 EDIT 对齐")
        print(json.dumps({"children": h.children()}, ensure_ascii=False, indent=2))
        # expose all logs for debugging only
        (out / "qa-probe.json").write_text(json.dumps({"records": h.records, "children": h.children()}, ensure_ascii=False, indent=2), encoding="utf-8")
    finally:
        print(json.dumps({"cleanup": h.close()}, ensure_ascii=False))
    return 0


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--output", type=Path, default=DEFAULT_OUT)
    ap.add_argument("--probe", action="store_true")
    ap.add_argument("--seed-empty-settings", action="store_true",
                    help="仅沙箱预置空 Claude settings 夹具，使 Apply 成功与 Undo 可实测；默认不预置")
    args = ap.parse_args()
    out = args.output.resolve()
    if args.probe:
        return probe(out)
    mock = MockApi()
    mock.start()
    h = Harness(out, mock_port=mock.port, seed_empty_settings=args.seed_empty_settings)
    h.mock = mock
    cleanup = None
    rc = 0
    try:
        h.launch()
        h.mock_port = mock.port
        run_initial_flow(h)
        run_main_actions(h)
        h.mock_requests = mock.snapshot()
        cleanup = h.close()
        save_run_json(h, cleanup, "interaction")
        print(f"captured {len(h.records)} screens; exit_code={cleanup.get('exit_code')}")
    except Exception as exc:
        h.fatal = f"{type(exc).__name__}: {exc}"
        traceback.print_exc()
        rc = 1
        cleanup = h.close()
        try:
            h.mock_requests = mock.snapshot()
            save_run_json(h, cleanup, "failed")
        except Exception:
            traceback.print_exc()
    finally:
        mock.stop()
    return rc


if __name__ == "__main__":
    sys.exit(main())
