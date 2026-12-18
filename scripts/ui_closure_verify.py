#!/usr/bin/env python3
"""Final-state acceptance for supplier save / clipboard / delete, with sandbox cleanup.

This is a verification harness only. It launches the already-built exe with
private LOCALAPPDATA/APPDATA/USERPROFILE and never writes to the real profile.
The only external state it touches temporarily is the Windows clipboard (for
the real Copy Key button); it snapshots every raw DIB format first, then
restores and byte-verifies it. Clipboard contents are never logged.
"""
from __future__ import annotations

import argparse
import ctypes
import datetime as dt
import hashlib
import json
import math
import sys
import time
import traceback
from pathlib import Path

import win32clipboard
import win32con
import win32crypt
import win32gui

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import ui_interaction_acceptance as legacy
import ui_round3_verify as r3

ROOT = HERE.parent
DEFAULT_EXE = ROOT / "target" / "release" / "ClaudeSwitch.exe"
EXPECTED_SHA = "042ee86f85e4b2bafa4718f108e1fa94048838d9ee73d2618352b32abae2baf0"
VAULT_KEY = b"claude-switch.vault.dpapi.v1"
QUERY_TITLE = "晨露浅焙 · 验收样机"
QUERY_URL = "https://api.closure-roast.example/anthropic"
QUERY_MODEL = "closure-roast-alpha"
NEW_KEY = "sk-ant-cafe-closure-synthetic-0123456789"

# The product declares a 4200 ms auto-dismiss lifetime. Poll a handful of
# points inside the dark bottom toast; on the target build all five are
# (32,25,20) while it is visible and the cream page background otherwise.
INTENDED_TOAST_MS = 4200
TOAST_DISMISS_BUDGET_MS = 5000  # intended lifetime + generous scheduler tolerance
TOAST_MARKER_POINTS = ((315 / 1669, 1167 / 1227), (400 / 1669, 1150 / 1227),
                       (500 / 1669, 1180 / 1227), (1000 / 1669, 1135 / 1227),
                       (834 / 1669, 1180 / 1227))


def utcnow():
    return dt.datetime.now(dt.timezone.utc).isoformat(timespec="seconds")


def read_vault_dpapi(path: Path) -> dict:
    raw = path.read_bytes()
    if raw[:8] != b"CLSWVLT1":
        raise ValueError("unexpected vault header")
    _, plain = win32crypt.CryptUnprotectData(raw[12:], VAULT_KEY, None, None, 0)
    value = json.loads(plain.decode("utf-8"))
    return {"header": raw[:8].decode("ascii"), "version": int.from_bytes(raw[8:12], "little"),
            "next_id": value["next_id"], "providers": value["providers"],
            "history_len": len(value.get("history") or []), "pending": value.get("pending"),
            "encrypted_bytes": len(raw)}


def find_provider(vault: dict, name: str):
    return next((p for p in vault["providers"] if p["name"] == name), None)


def toast_present(image) -> bool:
    """True when the dark bottom feedback overlay is visible in a real capture."""
    rgb = image.convert("RGB")
    w, h = rgb.size
    dark = 0
    for fx, fy in TOAST_MARKER_POINTS:
        r, g, b = rgb.getpixel((round(fx * w), round(fy * h)))
        dark += r < 85 and g < 80 and b < 80
    return dark >= 3


def wait_toast_dismissed(h, timeout=13.0, poll=0.12):
    """Read-only timing probe: wait for the real toast to auto-dismiss.

    No extra input is injected during the wait. Duration is measured from
    first observation to first absent observation, so it is a conservative
    (slightly short) estimate of the visible lifetime.
    """
    started = time.monotonic()
    first_seen = None
    samples = 0
    while True:
        samples += 1
        now = time.monotonic()
        present = toast_present(h.snapshot())
        if present and first_seen is None:
            first_seen = now
        if not present and first_seen is not None:
            return {"initially_visible": True, "auto_dismissed": True,
                    "first_seen_s": round(first_seen - started, 3),
                    "disappeared_s": round(now - started, 3),
                    "visible_duration_ms": round((now - first_seen) * 1000),
                    "poll_samples": samples, "timed_out": False}
        if now - started >= timeout:
            return {"initially_visible": first_seen is not None,
                    "auto_dismissed": False, "first_seen_s": None if first_seen is None else round(first_seen - started, 3),
                    "disappeared_s": None, "visible_duration_ms": None,
                    "poll_samples": samples, "timed_out": True}
        time.sleep(poll)


def toast_close_rect(width, height, lines=1):
    """Mirror src/ui/view.rs toast_layout for a single-line toast without native EDITs."""
    w = min(780.0, max(width - 32.0, 200.0))
    h = 24.0 + 2.0 + lines * 21.6
    x = round((width - w) / 2.0)
    y = height - 24.0 - h
    return [x + w - 6.0 - 44.0, y + h / 2.0 - 22.0, 44.0, 44.0]


# --------------------------- lossless clipboard guard ---------------------------
def _open_clip():
    last = None
    for _ in range(30):
        try:
            win32clipboard.OpenClipboard()
            return
        except Exception as exc:
            last = exc
            time.sleep(0.08)
    raise RuntimeError(f"cannot open clipboard: {last}")


def clip_raw_snapshot() -> dict:
    """Capture raw serializable formats. Handles like CF_BITMAP are synthesized
    from CF_DIB; we never serialize an HGLOBAL handle as bytes."""
    _open_clip()
    try:
        formats = []
        raw = {}
        f = 0
        while True:
            f = win32clipboard.EnumClipboardFormats(f)
            if not f:
                break
            formats.append(int(f))
            if f in (win32con.CF_BITMAP, win32con.CF_METAFILEPICT, win32con.CF_PALETTE,
                     win32con.CF_ENHMETAFILE):
                continue
            try:
                val = win32clipboard.GetClipboardData(f)
            except Exception:
                continue
            if isinstance(val, (bytes, str)):
                raw[int(f)] = val
        return {"formats": formats, "raw": raw}
    finally:
        win32clipboard.CloseClipboard()


def clip_restore(raw: dict) -> dict:
    _open_clip()
    try:
        win32clipboard.EmptyClipboard()
        for f, val in sorted(raw.items()):
            win32clipboard.SetClipboardData(f, val)
    finally:
        win32clipboard.CloseClipboard()
    time.sleep(0.25)
    now = clip_raw_snapshot()
    return {"attempted": True, "matched": now["raw"] == raw, "formats_after": now["formats"],
            "raw_formats_compared": sorted(raw), "raw_lengths": {str(k): len(v) for k, v in raw.items()}}


def clip_text_now() -> str:
    _open_clip()
    try:
        return win32clipboard.GetClipboardData(win32con.CF_UNICODETEXT)
    finally:
        win32clipboard.CloseClipboard()


# ------------------------- editor layout, mirrored for aiming -------------------
def ceil_text(s: str, size: float) -> float:
    return float(math.ceil(r3.width(s, size)))


def btn_width(label: str, icon: float | None, pad: float, font: float, gap: float) -> float:
    text = ceil_text(label, font)
    return float(math.ceil(text + ((icon + gap) if icon is not None else 0.0) + 2 * pad + 2.0))


def est_lines(s: str, max_w: float, size: float) -> int:
    max_w = max(max_w, size * 2.0)
    total = 0
    for para in s.split("\n"):
        lines, w = 1, 0.0
        for c in para:
            cw = r3.width(c, size)
            if w + cw > max_w and w > 0:
                lines += 1
                w = 0.0
            w += cw
        total += lines
    return max(total, 1)


def new_editor_buttons(w: float, h: float, base_url: str) -> dict:
    """Only the footer geometry needed to aim at Save; mirrors src/ui/view.rs.
    base_url is the real value read back from the native editor."""
    app_w = max(w - 32.0, 320.0)
    inner_w = app_w - 64.0
    inner_x = 16.0 + 32.0
    title_font = min(max(w * 0.021, 24.0), 30.0)
    title_lines = est_lines("新增供应商", inner_w, title_font * 0.96)
    lead = "更新连接信息与模型目录。保存只写入本工具的供应商库，不会改动 Claude 配置。"
    lead_lines = est_lines(lead, min(620.0, inner_w), 13.5)
    hero_h = 17.0 + 17.5 + 8.0 + title_lines * title_font * 1.27 + 5.0 + lead_lines * 21.6 + 15.0
    fields_w = inner_w - 184.0 - 28.0

    def head_h(p):
        return 20.5 + 17.0 * 1.4 + 5.0 + est_lines(p, 184.0, 12.5) * 20.625

    name_w = max((fields_w - 16.0) * 0.58 / 2.0, 170.0)
    if name_w > fields_w - 16.0 - 170.0:
        name_w = max(fields_w - 16.0 - 170.0, 120.0)
    url_w = max(fields_w - 16.0 - name_w, 0.0)
    name_hint_h = est_lines("用于区分不同供应商，仅保存在本地。", name_w, 12.0) * 18.6
    url_hint_h = est_lines("勿以 /v1 结尾；Claude Code 会追加 /v1/messages。", url_w, 12.0) * 18.6
    row1_h = max(24.5 + 44.0 + 4.0 + name_hint_h, 24.5 + 44.0 + 4.0 + url_hint_h)
    murl_hint = "可填基址（如 https://api.minimax.cn/v1）或完整 /v1/models；只用于本工具拉取模型目录，不会写入 Claude 配置。"
    s1_fields_h = 17.0 + row1_h + 13.0 + 24.5 + 44.0 + 4.0 + est_lines(murl_hint, fields_w, 12.0) * 18.6 - 17.0
    s1_h = 17.0 + max(s1_fields_h, head_h("给供应商起个名字，并填写 Claude Code 要访问的兼容地址。")) + 15.0
    token = base_url.strip().rstrip("/") if base_url.strip() else "{Base URL}"
    caption = f"未填写模型列表地址时，默认请求 {token}/v1/models。"
    auth_w = min(264.0, max((fields_w - 16.0) * 0.5, 120.0))
    key_w = max(fields_w - 16.0 - auth_w, 0.0)
    key_hint = "必填：请粘贴 API Key；输入框为密码样式，不会显示明文。"
    key_hint_h = est_lines(key_hint, key_w, 12.0) * 18.6
    s2_fields_h = (44.0 + 3.0 + 44.0 + 4.0 + key_hint_h)
    s2_h = 15.0 + max(s2_fields_h, head_h("按供应商的 Anthropic 兼容文档，选择认证方式并填写对应凭据。")) + 15.0
    aside_w = min(max(fields_w * 0.26, 240.0), 360.0, max(fields_w - 16.0 - 120.0, 0.0))
    caption_lines = est_lines(caption, aside_w - 30.0, 11.5)
    aside_content = 15.0 + 44.0 + (12.0 + caption_lines * 17.825) + 15.0
    models_layout_h = max(aside_content, 176.0)
    s3_fields_h = 24.5 + models_layout_h
    s3_h = 15.0 + max(s3_fields_h, head_h("手动维护，或从供应商接口拉取列表。第一行模型将作为该供应商的默认选择。")) + 15.0
    save_w = max(btn_width("保存供应商", 18.0, 20.0, 14.0, 8.0), 120.0)
    cancel_w = max(btn_width("取消", None, 16.0, 14.0, 8.0), 62.0)
    feedback_w = max(inner_w - (cancel_w + 8.0 + save_w) - 24.0, 100.0)
    note_h = est_lines("拉取结果只填入当前编辑框；保存只会更新本工具的供应商库，不会修改 Claude 配置。", feedback_w - 21.0, 12.0) * 19.2
    footer_content = max(note_h, 46.0)
    footer_h = 1.0 + 12.0 + footer_content + 12.0
    footer_top_rel = hero_h + s1_h + 1.0 + s2_h + 1.0 + s3_h + 1.0
    content_h = 78.0 + hero_h + footer_top_rel + footer_h + 20.0
    max_scroll = max(content_h - h, 0.0)
    base = 78.0 - max_scroll
    by = base + footer_top_rel + 1.0 + 12.0 + (footer_content - 46.0) / 2.0
    return {"save": [inner_x + inner_w - save_w, by, save_w, 46.0],
            "footer_y": base + footer_top_rel, "max_scroll": max_scroll,
            "painted_content_h": content_h, "caption": caption}


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--out", type=Path, default=ROOT / "target" / "ui-closure")
    ap.add_argument("--exe", type=Path, default=DEFAULT_EXE)
    ap.add_argument("--expected-sha", default=None,
                    help="require this exact executable SHA-256 (default: pinned reviewed build)")
    args = ap.parse_args()
    out = args.out.resolve()
    out.mkdir(parents=True, exist_ok=True)
    exe = args.exe.resolve()
    report = {"script": "scripts/ui_closure_verify.py", "started_utc": utcnow(), "command": " ".join(sys.argv),
              "status": "running", "checks": [], "observations": [], "screenshots": []}

    def checkpoint():
        tmp = out / "report.json.tmp"
        tmp.write_text(json.dumps(report, ensure_ascii=False, indent=2), encoding="utf-8")
        tmp.replace(out / "report.json")

    def add(cid, ok, detail):
        report["checks"].append({"id": cid, "status": "pass" if ok else "fail", "detail": detail})
        checkpoint()
        print(f"[{'PASS' if ok else 'FAIL'}] {cid}: {detail}", flush=True)
        return bool(ok)

    def note(key, value):
        report["observations"].append({key: value})
        checkpoint()

    h = None
    clip_before = None
    clip_meta = {}
    try:
        digest = hashlib.sha256(exe.read_bytes()).hexdigest()
        report["exe"] = {"path": str(exe), "sha256": digest, "bytes": exe.stat().st_size,
                         "mtime": dt.datetime.fromtimestamp(exe.stat().st_mtime).astimezone().isoformat(timespec="seconds")}
        expected_sha = (args.expected_sha or EXPECTED_SHA).lower()
        if not add("exe.expected_build", digest == expected_sha, f"SHA-256 {digest} (expected reviewed build {expected_sha})"):
            raise RuntimeError("executable changed; do not attribute this pass to another build")
        owned_before = legacy.existing_pids()
        if owned_before:
            raise RuntimeError(f"a ClaudeSwitch window already exists for pid(s) {owned_before}; refusing to disturb it")

        clip_before = clip_raw_snapshot()
        clip_meta = {"original_formats": clip_before["formats"],
                     "captured_raw": {str(k): len(v) for k, v in clip_before["raw"].items()}}
        report["clipboard"] = clip_meta
        note("clipboard_backup_meta_only", clip_meta)

        h = r3.Round3Harness(out, exe, 0)
        h.park()
        initial = h.snap("closure-01-initial-main.png", "seeded idle main before closure checks")
        vault_path = h.vault
        settings_path = h.settings
        vault0 = read_vault_dpapi(vault_path)
        settings0_hash = hashlib.sha256(settings_path.read_bytes()).hexdigest()
        original_ids = [p["id"] for p in vault0["providers"]]
        report["seed"] = {"provider_count": len(vault0["providers"]), "model_counts": [len(p["models"]) for p in vault0["providers"]],
                          "first_names": [p["name"] for p in vault0["providers"][:3]], "vault_encrypted_bytes": vault0["encrypted_bytes"]}
        note("launch", {"pid": h.pid, "client_rect_physical": [h.client_w, h.client_h], "scale": h.scale,
                        "logical_client": [h.client_w / h.scale, h.client_h / h.scale],
                        "vault_path_is_sandbox": str(vault_path).startswith(str(h.run_dir)),
                        "settings_path_is_sandbox": str(settings_path).startswith(str(h.run_dir))})

        # ---- existing real action: apply -> persisted settings -> wait -> undo ----
        g = h.geo()
        h.click_rect(g.apply, settle=.15)
        applied_img = h.snap("closure-02-applied-toast.png", "after Apply on original seeded selection: success toast")
        apply_toast = wait_toast_dismissed(h)
        note("toast_apply_timing", apply_toast)
        add("toast.apply_auto_dismiss_within_budget",
            apply_toast["auto_dismissed"] and apply_toast["visible_duration_ms"] <= TOAST_DISMISS_BUDGET_MS,
            f"observed visible duration={apply_toast['visible_duration_ms']} ms; product TOAST_MS={INTENDED_TOAST_MS} ms; budget={TOAST_DISMISS_BUDGET_MS} ms; timed_out={apply_toast['timed_out']}")
        s1 = json.loads(settings_path.read_text(encoding="utf-8"))
        env1 = s1.get("env", {})
        expected_model = r3.PROVIDERS[0][2][0]
        public_env1 = {k: ("<redacted>" if any(x in k.upper() for x in ("KEY", "TOKEN")) else v) for k, v in env1.items()}
        note("apply_env_public", public_env1)
        add("action.apply", env1.get("ANTHROPIC_MODEL") == expected_model, f"sandbox settings model={env1.get('ANTHROPIC_MODEL')!r}, expected {expected_model!r}")
        h.park()
        h.snap("closure-02b-main-after-apply-toast-dismissed.png", "neutral-parked main after the Apply toast actually auto-dismissed")
        attempts = []
        for attempt in range(1, 4):
            g = h.geo()
            ux, uy = h.center(g.undo)
            h.activate()
            h.move(ux, uy)
            time.sleep(.28)
            h.click(ux, uy, settle=.28)
            e_now = json.loads(settings_path.read_text(encoding="utf-8")).get("env", {})
            attempts.append({"attempt": attempt, "target_logical": [round(ux, 2), round(uy, 2)],
                             "model_after": e_now.get("ANTHROPIC_MODEL")})
            note("undo_attempts", attempts)
            if e_now.get("ANTHROPIC_MODEL") == r3.OLD_SETTINGS["env"]["ANTHROPIC_MODEL"]:
                break
            time.sleep(.45)
        undo_img = h.snap("closure-03-after-undo.png", "after Undo: original legacy synthetic Claude settings restored")
        env2 = json.loads(settings_path.read_text(encoding="utf-8")).get("env", {})
        add("action.undo", env2.get("ANTHROPIC_MODEL") == r3.OLD_SETTINGS["env"]["ANTHROPIC_MODEL"] and env2.get("ANTHROPIC_BASE_URL") == r3.OLD_SETTINGS["env"]["ANTHROPIC_BASE_URL"],
            f"after Undo: model={env2.get('ANTHROPIC_MODEL')!r}; base restored={env2.get('ANTHROPIC_BASE_URL') == r3.OLD_SETTINGS['env']['ANTHROPIC_BASE_URL']}; settings equal original bytes={hashlib.sha256(settings_path.read_bytes()).hexdigest() == settings0_hash}")
        undo_toast = wait_toast_dismissed(h)
        note("toast_undo_timing", undo_toast)
        add("toast.undo_auto_dismiss_within_budget",
            undo_toast["auto_dismissed"] and undo_toast["visible_duration_ms"] <= TOAST_DISMISS_BUDGET_MS,
            f"observed visible duration={undo_toast['visible_duration_ms']} ms; product TOAST_MS={INTENDED_TOAST_MS} ms; budget={TOAST_DISMISS_BUDGET_MS} ms; timed_out={undo_toast['timed_out']}")
        h.park()
        pre_existing = h.snap("closure-03b-main-before-existing-editor.png", "neutral-parked main baseline before opening existing editor; only after undo toast really auto-dismissed")
        settings_baseline_hash = hashlib.sha256(settings_path.read_bytes()).hexdigest()
        note("settings_hash_equal_initial_after_undo", settings_baseline_hash == settings0_hash)

        # ---- existing supplier: open real editor, copy real masked key, Esc cancel ----
        h.park()
        g = h.geo()
        h.click_rect(g.edit_delete()[0], settle=.85)
        existing_img = h.snap("closure-04-existing-editor-before-copy.png", "existing first supplier editor; real Copy Key button")
        h.refresh_geometry()
        edits = [r for r in h.children() if r.get("class", "").lower() == "edit" and r.get("visible") and r.get("enabled")]
        by_id = {r["ctrl_id"]: r for r in edits}
        prefill = {"visible_enabled_edits": sorted(by_id), "name_matches": h.child_text(0) == r3.PROVIDERS[0][0],
                   "url_matches": h.child_text(1) == r3.PROVIDERS[0][1].format(port=0),
                   "models_count": len([x for x in h.child_text(4).splitlines() if x.strip()]),
                   "key_length_only": by_id[133]["text_length"], "key_edit_is_masked_display": not by_id[133]["is_password"]}
        note("existing_editor_readback", prefill)
        krc = by_id[133]["client_rect"]
        sx, sy = h.scale, h.scale
        kx, ky, kw, kh = [v / sx for v in krc]
        copy_w = btn_width("复制 Key", 14.0, 11.0, 12.0, 6.0)
        copy_btn = [kx + kw - copy_w, ky - 47.0, copy_w, 44.0]
        note("copy_button_target", {"key_native_rect_logical": [round(v, 2) for v in (kx, ky, kw, kh)], "copy_rect_logical": [round(v, 2) for v in copy_btn]})
        cx, cy = h.center(copy_btn)
        h.activate()
        h.click(cx, cy, settle=.75)
        copied = clip_text_now()
        copied_img = h.snap("closure-05-after-copy-key.png", "after real Copy Key click; copied feedback in existing editor")
        add("existing_editor.prefill_masked", prefill["name_matches"] and prefill["url_matches"] and prefill["models_count"] == len(r3.PROVIDERS[0][2]) and prefill["key_edit_is_masked_display"] and prefill["key_length_only"] >= 20,
            f"native fields read back: {prefill}")
        add("existing_editor.copy_key", copied == legacy.QA_KEY, f"clipboard text equals original synthetic QA key={copied == legacy.QA_KEY}; length={len(copied)}; value not logged")
        # The pointer click focused a real native EDIT. Deliver Escape through
        # the actual foreground input queue, not a parent-directed post.
        h.activate()
        h.system_chord("ESC", settle=.9)
        edits_after_esc = [r for r in h.children() if r.get("class", "").lower() == "edit" and r.get("visible")]
        cancel_route = "system Escape"
        if edits_after_esc:
            # Fallback: move real focus to the non-interactive hero, then post.
            h.click(100.0, 80.0, settle=.4)
            h.chord("ESC", settle=.9)
            edits_after_esc = [r for r in h.children() if r.get("class", "").lower() == "edit" and r.get("visible")]
            cancel_route = "hero click (focus main) + Escape"
        h.park()
        baseline = h.snap("closure-06-main-after-existing-esc.png", "after Esc from unchanged existing editor, neutral pointer")
        v_after_esc = read_vault_dpapi(vault_path)
        add("existing_editor.esc_unchanged", not edits_after_esc and [p["id"] for p in v_after_esc["providers"]] == original_ids and r3.digest(baseline) == r3.digest(pre_existing),
            f"cancel route={cancel_route}; visible native EDIT controls after={len(edits_after_esc)}; provider ids unchanged={[p['id'] for p in v_after_esc['providers']] == original_ids}; pixel digest equals neutral-parked pre-existing main={r3.digest(baseline) == r3.digest(pre_existing)}")

        # ---- new supplier: real native typing, real save button ----
        g = h.geo()
        h.click_rect(g.add, settle=.9)
        before_fill = h.snap("closure-07-new-editor-empty.png", "new supplier editor, empty form, before typing")
        def native(cid):
            h.refresh_geometry()
            r = next(r for r in h.children() if r.get("class", "").lower() == "edit" and r.get("ctrl_id") == cid)
            rc = r["client_rect"]
            return [rc[0] / h.scale, rc[1] / h.scale, rc[2] / h.scale, rc[3] / h.scale]
        def type_into(cid, text, label):
            rc = native(cid)
            cx, cy = h.center(rc)
            h.activate()
            h.click(cx, cy, settle=.3)
            legacy.Harness.chord(h, "ctrl", "a", settle=.18)
            h.text(text, settle=.45)
            print(f"typed {label}: {len(text)} chars", flush=True)
        type_into(130, QUERY_TITLE, "supplier name")
        type_into(131, QUERY_URL, "base URL")
        type_into(134, QUERY_MODEL, "model id")
        type_into(133, NEW_KEY, "synthetic API key")
        h.park()
        filled_img = h.snap("closure-08-new-editor-filled.png", "new supplier form filled by real clicks/typing (key is password-masked)")
        h.refresh_geometry()
        edits_now = {r["ctrl_id"]: r for r in h.children() if r.get("class", "").lower() == "edit"}
        readback = {"name": h.child_text(0), "base_url": h.child_text(1), "models_url": h.child_text(2),
                    "models": h.child_text(4), "key_length": edits_now[133]["text_length"],
                    "key_password_style": edits_now[133]["is_password"],
                    "all_five_native_controls_visible": all(edits_now[c]["visible"] for c in (130, 131, 133, 134, 135))}
        note("new_editor_readback", readback)
        add("new_editor.typed_fields", readback["name"] == QUERY_TITLE and readback["base_url"] == QUERY_URL and readback["models_url"] == "" and readback["models"] == QUERY_MODEL and readback["key_length"] == len(NEW_KEY) and readback["key_password_style"],
            f"name/url/model read back exactly; key length={readback['key_length']} expected={len(NEW_KEY)}; password-style={readback['key_password_style']}; value never logged")

        btn = new_editor_buttons(h.client_w / h.scale, h.client_h / h.scale, readback["base_url"])
        note("save_geometry_mirror", {k: ([round(x, 2) for x in v] if isinstance(v, list) else round(v, 2) if isinstance(v, float) else v) for k, v in btn.items()})
        if btn["max_scroll"] > 0:
            # Parent-directed wheel avoids a native EDIT swallowing the gesture.
            h.wheel_safe(760.0, 500.0, -30, settle=.9)
        before_save = h.snap("closure-09-new-editor-bottom-before-save.png", "filled new editor scrolled to footer; target Save button visible")
        note("save_target_pointer", {"logical_rect": [round(v, 2) for v in btn["save"]], "scroll_expected": round(btn["max_scroll"], 2)})
        h.click_rect(btn["save"], settle=.22)
        after_click_img = h.snap("closure-10-after-save-success-toast.png", "after real click Save: expected success toast over main with new supplier")
        save_toast = wait_toast_dismissed(h)
        note("toast_save_timing", save_toast)
        add("toast.save_auto_dismiss_within_budget",
            save_toast["auto_dismissed"] and save_toast["visible_duration_ms"] <= TOAST_DISMISS_BUDGET_MS,
            f"observed visible duration={save_toast['visible_duration_ms']} ms; product TOAST_MS={INTENDED_TOAST_MS} ms; budget={TOAST_DISMISS_BUDGET_MS} ms; timed_out={save_toast['timed_out']}")

        # Poll disk after the real click; DPAPI decrypt is read-only. Never keep
        # synthetic plaintext key in report/log.
        vault1 = None
        for _ in range(35):
            try:
                candidate = read_vault_dpapi(vault_path)
                if find_provider(candidate, QUERY_TITLE):
                    vault1 = candidate
                    break
            except Exception:
                pass
            time.sleep(.15)
        saved = find_provider(vault1, QUERY_TITLE) if vault1 else None
        if saved is not None:
            norm = {k: v for k, v in saved.items() if k != "api_key"}
            report["saved_provider_public_fields"] = norm
            add("save.persisted_encrypted_vault", saved["id"] == 15 and saved["base_url"] == QUERY_URL and saved["models"] == [QUERY_MODEL] and saved["auth"] == "bearer" and saved.get("models_url") in (None, "") and saved.get("api_key") == NEW_KEY and vault1["next_id"] == 16,
                f"saved id={saved['id']}, next_id={vault1['next_id']}, public fields={norm}; synthetic key stored correctly={saved.get('api_key') == NEW_KEY} (not printed); vault v{vault1['version']} DPAPI readable")
            add("save.old_providers_preserved", [p["id"] for p in vault1["providers"]] == original_ids + [15] and len(vault1["providers"]) == len(vault0["providers"]) + 1,
                f"provider ids={ [p['id'] for p in vault1['providers']] }; original order/count preserved plus id15")
        else:
            add("save.persisted_encrypted_vault", False, f"new supplier {QUERY_TITLE!r} never appeared in sandbox DPAPI vault after real Save click")
        settings_after_save = hashlib.sha256(settings_path.read_bytes()).hexdigest()
        add("save.claude_settings_untouched", settings_after_save == settings_baseline_hash, f"sandbox Claude settings SHA-256 identical before/after saving supplier={settings_after_save == settings_baseline_hash}")
        # Success toast is dark/amber feedback on the bottom band. Compare the
        # main chrome and lower band against the filled editor; also inspect PNG.
        diff_save = r3.changed(before_save, after_click_img)
        add("save.visual_feedback", diff_save["changed_pixels"] > before_save.width * before_save.height * .35, f"filled editor -> post-click main with toast changed {diff_save}")
        # Now that the real toast has actually disappeared, park and capture
        # the main beneath it without injecting any dismissal input.
        h.park()
        main_after = h.snap("closure-11-main-after-save-toast-expired.png", "main after the saved toast really auto-dismissed: new supplier selected in library; Claude model/settings remain unchanged until Apply")
        vault2 = read_vault_dpapi(vault_path)
        add("save.visible_in_main", r3.changed(after_click_img, main_after)["changed_pixels"] > 2000 and find_provider(vault2, QUERY_TITLE) is not None,
            f"toast image -> toast-free main changed {r3.changed(after_click_img, main_after)}; saved provider still present in live DPAPI vault")
        note("post_save_settings_hash_equals_seed", hashlib.sha256(settings_path.read_bytes()).hexdigest() == settings0_hash)

        # ---- delete the just-saved provider: confirmation, cancel, confirm ----
        h.park()
        g = h.geo()
        h.click_rect(g.edit_delete()[1], settle=.75)
        modal_img = h.snap("closure-12-delete-confirm-for-saved-provider.png", "danger confirmation after clicking Delete with newly saved supplier selected")
        modal_diff = r3.changed(main_after, modal_img)
        add("delete.confirm_dialog_opened", modal_diff["changed_pixels"] > main_after.width * main_after.height * .25, f"main -> confirmation dialog changed {modal_diff}")
        h.chord("ESC", settle=.8)
        after_esc_del = h.snap("closure-13-after-delete-cancel-esc.png", "Esc canceled delete confirmation: saved provider retained")
        add("delete.cancel_retains_saved", find_provider(read_vault_dpapi(vault_path), QUERY_TITLE) is not None, "Esc from danger dialog: id15 supplier still present in sandbox vault")
        h.click_rect(g.edit_delete()[1], settle=.7)
        h.chord("ENTER", settle=.9)
        vault3 = None
        for _ in range(30):
            vault3 = read_vault_dpapi(vault_path)
            if find_provider(vault3, QUERY_TITLE) is None:
                break
            time.sleep(.15)
        deleted_img = h.snap("closure-14-main-after-confirm-delete.png", "after confirming dangerous dialog: saved provider actually removed from vault/list/hero")
        add("delete.confirm_actually_deletes", vault3 is not None and find_provider(vault3, QUERY_TITLE) is None and [p["id"] for p in vault3["providers"]] == original_ids,
            f"saved supplier absent from DPAPI vault after Return confirm; ids restored to original={vault3 is not None and [p['id'] for p in vault3['providers']] == original_ids}; diff from modal view={r3.changed(main_after, deleted_img)}")
        # Delete success creates another real toast. Its X is a self-drawn 44px
        # hit target at the right end. Click it while visible, with no Escape
        # and without waiting for the auto timer.
        close_rect = toast_close_rect(h.client_w / h.scale, h.client_h / h.scale)
        close_seen = toast_present(deleted_img)
        time.sleep(.15)
        deleted_img_still = h.snapshot()
        close_seen = close_seen and toast_present(deleted_img_still)
        h.click_rect(close_rect, settle=.55)
        manually_closed = h.snap("closure-15-after-manual-close-button.png", "after clicking the real toast close target: dark overlay gone immediately, deletion remains committed")
        add("toast.close_button_dismisses", close_seen and not toast_present(manually_closed) and find_provider(read_vault_dpapi(vault_path), QUERY_TITLE) is None,
            f"dark toast visible before X click={close_seen}; logical close target center=({h.center(close_rect)[0]:.2f}, {h.center(close_rect)[1]:.2f}); toast still present after click={toast_present(manually_closed)}; deleted state retained=True")
        add("settings.still_untouched_after_delete", hashlib.sha256(settings_path.read_bytes()).hexdigest() == settings_baseline_hash,
            f"sandbox Claude settings byte-hash still equals seed after save + cancel + delete")
        report["screenshots"] = h.shots
        checkpoint()
    except Exception as exc:
        report["fatal"] = f"{type(exc).__name__}: {exc}"
        report["traceback"] = traceback.format_exc()
        checkpoint()
        print(report["traceback"], file=sys.stderr, flush=True)
    finally:
        if h is not None:
            try:
                report["cleanup"] = h.close()
            except Exception as exc:
                report["cleanup_error"] = f"{type(exc).__name__}: {exc}"
        if clip_before is not None:
            try:
                clip_report = clip_restore(clip_before["raw"])
                clip_meta.update(clip_report)
                clip_meta["restored_exactly"] = clip_report["matched"]
                add("clipboard.restored_bit_for_bit", clip_report["matched"], f"original formats={clip_before['formats']}; raw formats restored & byte-compared={clip_report['matched']}; lengths={clip_meta.get('raw_lengths')}; pixel/bitmap handle was synthesized, not stored as bytes")
            except Exception as exc:
                clip_meta.update({"attempted": True, "matched": False, "error": f"{type(exc).__name__}: {exc}"})
                add("clipboard.restored_bit_for_bit", False, f"clipboard restore failed: {type(exc).__name__}: {exc}")
        report["screenshots"] = h.shots if h is not None else []
        counts = {s: sum(c["status"] == s for c in report["checks"]) for s in ("pass", "fail")}
        report["counts"] = counts
        cleanup_ok = bool(report.get("cleanup", {}).get("closed") and report.get("cleanup", {}).get("sandbox_removed") and not report.get("cleanup", {}).get("window_after_close"))
        report["status"] = "passed" if not report.get("fatal") and counts["fail"] == 0 and cleanup_ok else "failed"
        report["finished_utc"] = utcnow()
        checkpoint()
        print(json.dumps({"status": report["status"], "counts": counts, "fatal": report.get("fatal"), "cleanup": report.get("cleanup"),
                          "clipboard": {k: v for k, v in clip_meta.items() if k != "raw"}}, ensure_ascii=False), flush=True)
    return 0 if report["status"] == "passed" else 1


if __name__ == "__main__":
    raise SystemExit(main())
