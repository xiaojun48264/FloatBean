"""Interactive Windows integration test for the isolated FloatBean verification host.

Runs only with its own foreground windows, using temporary Ctrl+Alt+digit
bindings. Run on an unlocked desktop with mouse and keyboard idle. No screen
capture, global hooks, foreground-app text queries or clipboard access.
"""
import ctypes as c
from ctypes import wintypes as w
import json
import os
from pathlib import Path
import subprocess
import sys
import time

clock = time.perf_counter
user = c.WinDLL("user32", use_last_error=True)
H, U, I, P, B = w.HWND, w.UINT, w.INT, c.c_void_p, w.BOOL


def api(name, ret, *args):
    f = getattr(user, name)
    f.argtypes = args
    f.restype = ret
    return f


api("SetProcessDpiAwarenessContext", B, P)(-4)
foreground = api("GetForegroundWindow", H)
set_front = api("SetForegroundWindow", B, H)
allow_front = api("AllowSetForegroundWindow", B, w.DWORD)
thread_id = api("GetWindowThreadProcessId", w.DWORD, H, P)
get_rect = api("GetWindowRect", B, H, P)
class_name = api("GetClassNameW", I, H, w.LPWSTR, I)
visible = api("IsWindowVisible", B, H)
cursor = api("GetCursorPos", B, P)
set_cursor = api("SetCursorPos", B, I, I)
window_at = api("WindowFromPoint", H, w.POINT)
create = api("CreateWindowExW", H, U, w.LPCWSTR, w.LPCWSTR, U, I, I, I, I, H, H, H, P)
position = api("SetWindowPos", B, H, H, I, I, I, I, U)
focus = api("SetFocus", H, H)
post = api("PostMessageW", B, H, U, w.WPARAM, w.LPARAM)
query = api("SendMessageTimeoutW", w.LPARAM, H, U, w.WPARAM, w.LPARAM, U, U, P)
peek = api("PeekMessageW", B, P, H, U, U, U)
send = api("SendInput", U, U, P, I)
held = api("GetAsyncKeyState", w.SHORT, I)
system = api("GetSystemMetrics", I, I)
enumproc = c.WINFUNCTYPE(B, H, w.LPARAM)
enum = api("EnumWindows", B, enumproc, w.LPARAM)
destroy = api("DestroyWindow", B, H)
get_text = api("GetWindowTextW", I, H, w.LPWSTR, I)
get_dpi = api("GetDpiForWindow", U, H)
get_style = api("GetWindowLongW", w.LONG, H, I)
metrics = api("SystemParametersInfoW", B, U, U, P, U)
register = api("RegisterHotKey", B, H, I, U, U)
unregister = api("UnregisterHotKey", B, H, I)
client_to_screen = api("ClientToScreen", B, H, P)


class Key(c.Structure):
    _fields_ = [('vk', w.WORD), ('scan', w.WORD), ('flags', U),
                ('time', U), ('extra', c.c_size_t)]


class Mouse(c.Structure):
    _fields_ = [('x', I), ('y', I), ('data', U), ('flags', U),
                ('time', U), ('extra', c.c_size_t)]


class Event(c.Union):
    _fields_ = [('key', Key), ('mouse', Mouse)]


class Input(c.Structure):
    _fields_ = [('kind', U), ('event', Event)]


def pid(hwnd):
    process = w.DWORD()
    if hwnd:
        thread_id(hwnd, c.byref(process))
    return process.value


def kind(hwnd):
    buf = c.create_unicode_buffer(70)
    class_name(hwnd, buf, len(buf))
    return buf.value


def rect(hwnd):
    r = w.RECT()
    if not hwnd or not get_rect(hwnd, c.byref(r)):
        return 0, 0, 0, 0
    return r.left, r.top, r.right-r.left, r.bottom-r.top


def point():
    p = w.POINT()
    if not cursor(c.byref(p)):
        raise RuntimeError("no interactive input desktop")
    return p.x, p.y


def windows(cls=None, show=True):
    result = []

    @enumproc
    def collect(hwnd, _):
        if pid(hwnd) == host.pid and (not show or visible(hwnd)) and (not cls or kind(hwnd) == cls):
            result.append(hwnd)
        return True

    enum(collect, 0)
    return result


def log(*values):
    print(*values)
    print(*values, file=report, flush=True)


def check(ok, reason):
    if not ok:
        raise RuntimeError(reason)


def pump(seconds=0):
    global escapes
    until = clock()+seconds
    msg = w.MSG()
    while True:
        while peek(c.byref(msg), 0, 0, 0, 1):
            if msg.hWnd == edit and msg.message == 0x100 and msg.wParam == 27:
                escapes += 1
                continue
            user.TranslateMessage(c.byref(msg))
            user.DispatchMessageW(c.byref(msg))
        if clock() >= until:
            return
        time.sleep(0.003)


def wait(fn, timeout=2, description=None):
    end = clock()+timeout
    while not (value := fn()):
        check(host.poll() is None, "test host exited")
        if clock() > end:
            raise RuntimeError(f"timeout waiting for {description or fn.__name__}, own windows {[(kind(h),rect(h)) for h in windows()]}")
        pump(0.006)
    return value


def guard(target=None):
    check(point() == last, "pointer taken over")
    active = foreground()
    check(active and (active == root or pid(active) == host.pid), "focus left test windows")
    check(target is None or active == target, "unexpected test input target")
    check(not any(held(k) & 0x8000 for k in (1, 2, 16, 17, 18, 91, 92)), "input already held")


def wait_for_idle():
    info = (U * 2)(8, 0)
    end = clock()+55
    while clock() < end:
        check(user.GetLastInputInfo(c.byref(info)), "cannot verify idle desktop")
        elapsed = (c.windll.kernel32.GetTickCount()-info[1]) & 0xffffffff
        if 8000 <= elapsed < 0x80000000:
            return
        time.sleep(.5)
    raise RuntimeError("interactive desktop busy, no input sent")


def move(x, y):
    global last
    guard()
    inject([Input(0,Event(mouse=Mouse(int((x+0.5)*65536/system(0)),int((y+0.5)*65536/system(1)),0,0x8001)))])
    last = (x, y)


def inject(events):
    data = (Input * len(events))(*events)
    check(send(len(data), data, c.sizeof(Input)) == len(data), "SendInput unavailable")


def keys(target, *vks, repeats=1):
    events = [Input(1, Event(key=Key(k, 0, 0))) for k in vks]
    events += [events[-1]]*(repeats-1)
    events += [Input(1, Event(key=Key(k, 0, 2))) for k in reversed(vks)]
    guard(target)
    inject(events)
    pump(0.012)


def click(hwnd, x, y):
    p = w.POINT(0, 0)
    check(client_to_screen(hwnd, c.byref(p)), "client origin")
    scale = get_dpi(hwnd)/96
    move(p.x+round(x*scale), p.y+round(y*scale))
    pump(0.092)
    guard()
    check(window_at(w.POINT(*last)) == hwnd, "click would miss owned window")
    inject([Input(0, Event(mouse=Mouse(0, 0, 0, flag))) for flag in (2, 4)])
    pump(0.15)


def home():
    guard()
    set_front(root)
    focus(edit)
    pump(0.09)
    guard(root)


def tray(index):
    # Use Rune's own Windows notification callback and native menu, just as
    # rune/src/tray/win32_tests.rs does. Never operate Explorer's overflow UI.
    home()
    move(*away)
    h = wait(lambda: next(iter(windows("RuneTray", False)), None))
    check(allow_front(host.pid) and post(h, 0x8001, 1, 0x205), "tray callback")
    menu = wait(lambda: windows("#32768"))[0]
    pump(0.08)
    log("menu",rect(menu),"items",index)
    check(pid(foreground()) == host.pid, "tray did not activate")
    for key in [40]*(index+1)+[13]:
        keys(h, key)
    pump(0.22)


CANVAS = (502, 306)
COMPACT = (230, 37)
HOVERED = (238, 38)
OVERVIEW = (492, 297)
PROGRESS = (273, 37)
COMPLETED = (265, 46)


def start():
    global host, island, scale, inside, canvas
    host = subprocess.Popen([str(exe)], env=env, cwd=out, stdout=trace, stderr=trace,
                            creationflags=subprocess.CREATE_NO_WINDOW)
    island = wait(lambda: next((h for h in windows() if kind(h) == "RuneWindow"
                                and get_style(h, -20) & 128 and rect(h)[2] > 32), None), 12)
    pump(0.34)
    scale = get_dpi(island)/96
    canvas = rect(island)
    x, y, width, height = canvas
    inside = (x+width//2, y+round(18*scale))
    log("start", "monitors", system(80), "work", work.left, work.top, work.right, work.bottom,
        "dpi", get_dpi(island), "canvas", canvas, "passive", foreground() == root,
        "noactivate", bool(get_style(island,-20) & 0x8000000))
    check(foreground() == root, "startup stole focus")
    check(abs(width-CANVAS[0]*scale) < 2 and abs(height-CANVAS[1]*scale) < 2,
          "unexpected island canvas size")
    check(abs(inside[0]-(work.left+work.right)//2) <= 2 and abs(y-work.top-13*scale) < 2,
          "capsule off center")
    wait_face(COMPACT)


def face_left(face):
    # Logical offset from the fixed canvas centre. The progress layout also
    # reserves three transparent pixels after the ring.
    return -138 if face == PROGRESS else -face[0]/2


def target_at(dx, y):
    return window_at(w.POINT(inside[0]+round(dx*scale), canvas[1]+round(y*scale)))


def island_hit(hwnd, x, y):
    # Rune toggles WS_EX_TRANSPARENT for the entire HWND when the real cursor
    # is outside it. Query its WM_NCHITTEST implementation to sample the region
    # at a different position without moving the cursor during a transition.
    result = c.c_size_t()
    point_xy = (x & 0xffff) | ((y & 0xffff) << 16)
    if not query(hwnd, 0x84, 0, point_xy, 2, 250, c.byref(result)):
        raise RuntimeError("island hit test timed out")
    return result.value == 1  # HTCLIENT


def hit(dx, y):
    return island_hit(island, inside[0]+round(dx*scale), canvas[1]+round(y*scale))


def is_face(face):
    if not visible(island):
        return False
    check(rect(island) == canvas, "island canvas moved or resized")
    width, height = face
    left = face_left(face)
    right = left + width
    # Probe both sides of each boundary, allowing for DPI rounding and
    # antialiasing. A full rectangular hit mask must never satisfy this.
    return (hit(0, 1) and hit(0, height-2) and not hit(0, height+2)
            and hit(left+2, height/2) and not hit(left-2, height/2)
            and hit(right-2, height/2) and not hit(right+2, height/2)
            and not hit(left+1, 1) and not hit(right-1, 1))


def wait_face(face, timeout=2):
    wait(lambda: is_face(face), timeout, f"visible island {face}")


def click_face(face, x, y):
    check(is_face(face), "island changed before click")
    click(island, CANVAS[0]/2+face_left(face)+x, y)


def visible_height():
    # Along the centreline every face is solid from the top down. Discard
    # samples spanning a frame change or the transparent part of a fade.
    check(rect(island) == canvas, "island canvas moved or resized during animation")
    x, lo = inside
    top = canvas[1]
    hi = top+canvas[3]
    if not island_hit(island, x, lo):
        return None
    while hi-lo > 1:
        y = (lo+hi)//2
        if island_hit(island, x, y):
            lo = y
        else:
            hi = y
    if island_hit(island, x, lo) and not island_hit(island, x, hi):
        return hi-top
    return None


def sample(duration, front=None):
    start = clock()
    result = []
    while clock()-start < duration:
        if front:
            check(foreground() == front, "focus changed during sample")
        height = visible_height()
        if height is not None and (not result or height != result[-1][1]):
            result.append((round((clock()-start)*1000), height))
        pump(0.004)
    check(result, "no visible island samples")
    return result


def monitor_hover():
    check(target_at(face_left(COMPACT)+1, 1) == root and target_at(0, 80) == root,
          "transparent corner or empty canvas blocked input")
    check(island_hit(island, *inside), "capsule centre missed")
    move(*away)
    pump(.09)
    start = clock()
    move(*inside)
    typed = 0
    while clock()-start < 0.246:
        keys(root, ord("1"))
        typed += 1
        # The capsule widens slightly during dwell, before opening.
        check(hit(0, COMPACT[1]-2) and not hit(0, HOVERED[1]+2)
              and not hit(HOVERED[0]/2+2, 18), "early expansion")
    move(*away)
    elapsed = int((clock()-start)*1000)
    pump(0.5)
    buf = c.create_unicode_buffer(128)
    get_text(edit, buf, len(buf))
    check(is_face(COMPACT) and buf.value == "1"*typed and typed >= 5, "lost characters or early open")
    log("I01 transparent corner and empty canvas, hover_ms", elapsed, "typed and received", typed)
    move(*inside)
    frames = sample(0.82, root)
    log("center hit",window_at(w.POINT(*inside)) == island,hex(get_style(island,-20)))
    log("I02 open (ms, hit height px)", frames)
    opening = [ms for ms, h in frames if h > (HOVERED[1]+2)*scale]
    check(len(opening) > 2 and opening[0] >= 280 and is_face(OVERVIEW), "hover threshold")
    keys(root, 27)
    check(escapes == 1 and is_face(OVERVIEW), "passive Esc")
    log("I03 passive Esc delivered to external Edit", escapes)
    move(*away)
    pump(0.20)
    move(*inside)
    check(len(sample(0.43, root)) == 1 and is_face(OVERVIEW), "return did not cancel collapse")
    move(*away)
    frames = sample(0.95, root)
    log("I02 close (ms, hit height px)", frames)
    check(len(frames) > 2 and frames[1][0] >= 425 and is_face(COMPACT), "leave threshold")


def active():
    home()
    keys(root, 17, 18, chords[0], repeats=4)
    wait_face(OVERVIEW)
    pump(0.2)
    log("I07 repeated down", "activated", foreground() == island)
    check(foreground() == island, "hotkey did not activate")
    keys(island, 27)
    wait_face(COMPACT)
    pump(0.26)
    log("I03 active Esc restored external Edit", foreground() == root)
    check(foreground() == root, "focus left on collapsed capsule")


def rapid_escape():
    keys(root, 17, 18, chords[0])
    wait(lambda: foreground() == island)
    keys(island, 27)
    pump(0.52)
    check(is_face(COMPACT) and foreground() == root, "Esc during opening")
    keys(root, 27)
    check(escapes == 2, "external edit did not regain keyboard")
    log("I03 Esc during opening, next Esc delivered to Edit")


def full_screen():
    home()
    check(position(root, 0, 0, 0, system(0), system(1), 0x10), "fullscreen")
    wait(lambda: not visible(island))
    log("I06 borderless fullscreen hidden")
    keys(root, 17, 18, chords[0])
    wait_face(OVERVIEW)
    pump(0.19)
    check(foreground() == island, "fullscreen temporary focus")
    keys(island, 27)
    wait(lambda: foreground() == root and not visible(island))
    log("I06 temporary activation, Esc and re-hide")
    tray(4)
    home()
    position(root, 0, system(0)//2-420, 0, 840, away[1]+120, 0x10)
    pump(0.38)
    check(not visible(island), "manual hide lost")
    tray(4)
    wait_face(COMPACT)
    home()
    log("I06 manual hide survived exit, native tray restored")


def result():
    for pick in [False, True]:
        home()
        keys(root, 17, 18, chords[2])
        wait_face(PROGRESS)
        pump(0.20)
        check(is_face(PROGRESS), "progress shift")
        left = face_left(PROGRESS)
        check(hit(left+228, 18) and hit(left+254, 18), "progress body or ring missed")
        check(not hit(left+233, 18), "progress gap did not pass through")
        wait_face(COMPLETED)
        t = clock()
        pump(0.27)
        check(foreground() == root, "completion stole focus")
        if pick:
            click_face(COMPLETED, 197, 23)
        else:
            wait_face(COMPACT, 3)
            elapsed = clock()-t
            check(1.8 <= elapsed < 2.4, "completion lifetime")
            log("I04 progress gap passes through, timeout_ms", round(elapsed*1000))
            tray(10)
        panel = main_window()
        keys(panel, 27)
        pump(0.16)
        if visible(panel):
            keys(panel, 27)
            pump(0.13)
        log("I04 result window opened by", "click" if pick else "tray")
        home()
        move(*away)
        wait_face(COMPACT)


def main_window():
    h = wait(lambda: next((hwnd for hwnd in windows("RuneWindow")
                           if hwnd != island and not get_style(hwnd,-20) & 128), None))
    pump(0.3)
    wait(lambda: foreground() == h)
    return h


def editor():
    h = wait(lambda: next((hwnd for hwnd in windows("RuneWindow")
                           if hwnd != island and get_style(hwnd,-20) & 128 and rect(hwnd)[2] > 500), None))
    wait(lambda: foreground() == h)
    pump(0.24)
    keys(h, 27)
    wait(lambda: not visible(h))
    check(foreground() == root, "editor failed to return focus")
    log("I03 editor Esc returned to external Edit")


def shortcut():
    # The capture chord is held by this separate process until the end.
    check("primary conflict=true" in raw_host(), "no startup conflict")
    tray(5)
    editor()
    tray(0)
    settings = main_window()
    click(settings, 370, 83)
    click(settings, 124, 392)
    keys(settings, 17, 18, chords[3])
    keys(settings, 13)
    wait(lambda: "save success=true conflict=false" in raw_host(), 4)
    pump(0.15)
    saved = read_prefs()["hotkeys"]["captureRegion"].split("+")
    check(sorted(saved) == sorted(["Ctrl", "Alt", chr(chords[3])]), "rebind failed")
    log("I07 startup conflict, native tray capture, UI rebind")
    click(settings, 120, 82)
    keys(settings, 27)
    pump(0.22)
    if visible(settings):
        keys(settings, 27)
        pump(0.22)
    home()
    keys(root, 17, 18, chords[3], repeats=4)
    editor()
    check(raw_host().count("shortcut CaptureRegion") == 1, "duplicate dispatch")
    log("I07 four key-downs, one capture dispatch")


def read_prefs():
    return json.loads((out/"FloatBean/settings.json").read_text(encoding="utf8"))


def raw_host():
    return (out/"host.txt").read_text(encoding="utf8", errors="replace")


def preferences():
    home()
    move(*inside)
    wait_face(OVERVIEW)
    pump(0.3)
    click_face(OVERVIEW, 417, 30)
    panel = main_window()
    move(*away)
    for x in (352, 260, 448):
        click(panel, x, 274)
    check(read_prefs()["island"]["primaryMetrics"] == ["cpu", "gpu", "disk", "memory", "network"],
          "five ordered metrics")
    for x in (70, 160, 448):
        click(panel, x, 274)
    click(panel, 466, 528)
    wait(lambda: raw_host().count("save success=true") >= 8, 4)
    prefs = read_prefs()["island"]
    log("I05 settings", prefs)
    check(prefs["primaryMetrics"] == ["disk", "memory"] and prefs["reducedMotion"], "settings not applied")
    keys(panel, 27)
    wait(lambda: not visible(panel))
    home()
    move(*away)
    tray(9)
    wait(lambda: host.poll() is not None, 4)
    home()
    start()
    check("metrics=[Disk, Memory] reduced=true" in raw_host(), "restart lost settings")
    move(*inside)
    frames = sample(.73, root)
    # A fractional boundary pixel may become transparent during the fade.
    # Accept one physical pixel of rounding but no intermediate sizes.
    reduced_faces = []
    for _, height in frames:
        face = next((f for f in (COMPACT, OVERVIEW) if abs(height-f[1]*scale) <= 1), None)
        if not reduced_faces or reduced_faces[-1] != face:
            reduced_faces.append(face)
    check(is_face(OVERVIEW) and reduced_faces == [COMPACT, OVERVIEW],
          f"unexpected reduced motion heights {frames}")
    log("I05 restart, reduced motion (ms, hit height px)", frames)
    move(*away)
    wait_face(COMPACT)
    keys(root,17,18,chords[3])
    editor()
    log("I07 saved capture binding registered on relaunch")
    other = subprocess.Popen([str(exe)], env=env, cwd=out, stdout=trace, stderr=trace,
                             creationflags=subprocess.CREATE_NO_WINDOW)
    try:
        wait(lambda: other.poll() is not None, 5)
        check(other.returncode == 0 and host.poll() is None and raw_host().count("primary conflict=")==2,
              "duplicate instance")
        main_window()
        log("I07 secondary launch forwarded to the same host")
    finally:
        if other.poll() is None:
            other.terminate()
            other.wait(timeout=3)


def long_press():
    # A button up is guaranteed even if the 400 ms timer/foreground check fails.
    home()
    move(*inside)
    pump(.52)
    check(is_face(COMPACT), "long-press-only opened on hover")
    for duration in (.25, .62):
        guard(root)
        check(window_at(w.POINT(*last)) == island, "hold would miss island")
        inject([Input(0, Event(mouse=Mouse(0, 0, 0, 2)))])
        try:
            frames = sample(duration)
        finally:
            inject([Input(0, Event(mouse=Mouse(0, 0, 0, 4)))])
        pump(.35)
        if duration < .4:
            log("I02 short hold, compact", is_face(COMPACT), "returned", foreground()==root)
            check(is_face(COMPACT) and foreground()==root, "aborted hold kept focus")
        else:
            check(len(frames)>1 and frames[1][0]>=390 and is_face(OVERVIEW), "long press timing")
            log("I02 long press first change_ms",frames[1][0])
            keys(island,27)
            pump(.58)
            check(is_face(COMPACT) and foreground()==root,"long press Esc")
    move(*away)


def test():
    start()
    if "--press" in sys.argv:
        long_press()
        return
    if "--settings" not in sys.argv:
        monitor_hover()
        active()
        rapid_escape()
        full_screen()
    shortcut()
    result()
    preferences()


def main():
    global host, root, edit, away, last, escapes, env, trace, report, work, chords
    host, root, edit, escapes = None, None, None, 0
    report = (out/("hold.txt" if "--press" in sys.argv else "desktop.txt")).open("w", encoding="utf8")
    trace = (out/("hold-host.txt" if "--press" in sys.argv else "host.txt")).open("w", encoding="utf8")
    work = w.RECT()
    check(metrics(48, 0, c.byref(work), 0), "work area")
    start_point = last = point()
    old = foreground()
    mid = system(0)//2
    away = (mid, system(1)//2)
    reserved = set()
    try:
        chords = []
        for k in range(48, 58):
            if register(None, k, 0x4003, k):
                reserved.add(k)
                chords.append(k)
            if len(chords) == 4:
                break
        check(len(chords) == 4, "need four unused temporary Ctrl+Alt+digit chords")
        for k in (chords[0], chords[2], chords[3]):
            check(unregister(None, k), "release probe")
            reserved.remove(k)
        env = dict(os.environ, LOCALAPPDATA=str(out))
        settings = out/"FloatBean/settings.json"
        settings.parent.mkdir(exist_ok=True)
        bindings = dict(toggleIsland="Ctrl+Alt+"+chr(chords[0]), captureRegion="Ctrl+Alt+"+chr(chords[1]),
                        captureTranslation=None, translateSelection="Ctrl+Alt+"+chr(chords[2]))
        settings.write_text(json.dumps({"schemaVersion":1, "hotkeys":bindings,
            "island":{"interactionMode":"long-press" if "--press" in sys.argv else "hover-and-long-press"}}), encoding="utf8")
        # A top-level multiline Edit keeps the foreground and the input HWND
        # identical, so the probe never redirects focus after an Esc handoff.
        root = create(0x80, "EDIT", "", 0x90000004, mid-420, 0, 840, away[1]+120,
                      None, None, None, None)
        check(root, "test window")
        edit = root
        set_front(root)
        focus(edit)
        pump(0.15)
        if foreground() != root:
            # A process started in the background may not activate itself.
            # Click only on our own temporary input window, never another app.
            check(point() == start_point and foreground() == old, "desktop in use")
            check(position(root, -1, 0, 0, 0, 0, 0x13), "test window position")
            check(set_cursor(*away), "cursor")
            last = away
            pump(0.08)
            log("input check", point()==away, "own",pid(window_at(w.POINT(*away)))==os.getpid(), "rect",rect(root))
            check(point() == away and window_at(w.POINT(*away)) == root, "test window not on input desktop")
            check(not any(held(k) & 0x8000 for k in (1, 2, 16, 17, 18, 91, 92)), "input already held")
            inject([Input(0, Event(mouse=Mouse(0, 0, 0, flag))) for flag in (2, 4)])
            pump(0.15)
            position(root, -2, 0, 0, 0, 0, 0x13)
            focus(edit)
        check(foreground() == root, "could not activate control window")
        set_cursor(*away)
        last = away
        test()
    finally:
        if host and host.poll() is None:
            try:
                tray(9)
                host.wait(timeout=3)
            except Exception as exc:
                log("test host cleanup", str(exc))
                host.terminate()
                host.wait(timeout=4)
        for vk in reserved:
            unregister(None, vk)
        if point() == last:
            set_cursor(*start_point)
        if root:
            if foreground() == root and old:
                set_front(old)
            destroy(root)
        trace.close()
        report.close()


if __name__ == "__main__":
    exe = Path(sys.argv[1]).resolve(strict=True)
    out = exe.parent
    check(exe.name == "island_live.exe" and out.name.startswith("island-live-"), "isolated test host only")
    wait_for_idle()
    main()
