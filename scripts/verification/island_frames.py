"""Record only the island probe over its own opaque backplate. Windows x64.

Python 3 and FFmpeg. No desktop input or global shortcuts.
The probe sends pointer events directly to its own Rune tree.
"""
import csv
import ctypes as ct
from ctypes import wintypes as w
from pathlib import Path
import subprocess
import sys
import time

user, gdi = ct.windll.user32, ct.windll.gdi32
H, U, I, P = w.HWND, w.UINT, w.INT, ct.c_void_p


def api(dll, name, ret, *args):
    f = getattr(dll, name)
    f.restype, f.argtypes = ret, args
    return f


api(user, 'SetProcessDpiAwarenessContext', I, H)(-4)
create = api(user, 'CreateWindowExW', H, U, w.LPCWSTR, w.LPCWSTR, U, I, I, I, I, H, H, H, P)
position = api(user, 'SetWindowPos', I, H, H, I, I, I, I, U)
layered = api(user, 'SetLayeredWindowAttributes', I, H, U, ct.c_ubyte, U)
get_window = api(user, 'GetWindow', H, H, U)
get_rect = api(user, 'GetWindowRect', I, H, P)
visible = api(user, 'IsWindowVisible', I, H)
owner = api(user, 'GetWindowThreadProcessId', U, H, P)
destroy = api(user, 'DestroyWindow', I, H)
getdc = api(user, 'GetDC', H, H)
release = api(user, 'ReleaseDC', I, H, H)
compatible = api(gdi, 'CreateCompatibleDC', H, H)
dib = api(gdi, 'CreateDIBSection', H, H, P, U, P, H, U)
select = api(gdi, 'SelectObject', H, H, H)
blit = api(gdi, 'BitBlt', I, H, I, I, I, I, H, I, I, U)
delete_dc = api(gdi, 'DeleteDC', I, H)
delete = api(gdi, 'DeleteObject', I, H)


def clear_above(bg, pid, box):
    # Discard the sample if any unrelated window covers the test rectangle.
    h = get_window(bg, 3)  # GW_HWNDPREV
    x, y, width, height = box
    visited = set()
    while h and h not in visited:
        visited.add(h)
        r = w.RECT()
        if visible(h) and get_rect(h, ct.byref(r)):
            if r.right > x and r.bottom > y and r.left < x+width and r.top < y+height:
                process = U()
                owner(h, ct.byref(process))
                if process.value != pid:
                    return False
        h = get_window(h, 3)
    return not h and visible(bg)


def record(exe, destination):
    area = w.RECT()
    if not user.SystemParametersInfoW(48, 0, ct.byref(area), 0):
        raise RuntimeError("work area unavailable")
    dpi = user.GetDpiForSystem()
    width, height = [round(n*dpi/192)*2 for n in (544, 338)]
    x, y = (area.left+area.right-width)//2, area.top
    # STATIC SS_GRAYRECT, topmost, nonactivating, layered and click-through.
    bg = create(0x80800A8, 'STATIC', '', 0x80000005, x, y, width, height, 0, 0, 0, 0)
    if not bg or not layered(bg, 0, 255, 2) or not position(bg, -1, x, y, width, height, 0x50):
        raise RuntimeError("cannot isolate test background")
    dc = getdc(None)
    mem = compatible(dc)
    header = (I*10)(40, width, -height, 1 | (32 << 16))
    bits = P()
    image = dib(dc, header, 0, ct.byref(bits), None, 0)
    prev = select(mem, image)
    pixels = (ct.c_ubyte*(width*height*4)).from_address(bits.value)
    samples = []
    with (destination/'tour.txt').open('w') as trace:
        host = subprocess.Popen([str(exe), '--tour'], stdout=trace, stderr=trace,
                                creationflags=subprocess.CREATE_NO_WINDOW)
        try:
            clock = time.perf_counter
            start = clock()
            while host.poll() is None and clock()-start < 20:
                msg = w.MSG()
                while user.PeekMessageW(ct.byref(msg), None, 0, 0, 1):
                    user.TranslateMessage(ct.byref(msg))
                    user.DispatchMessageW(ct.byref(msg))
                ct.windll.dwmapi.DwmFlush()
                if not clear_above(bg, host.pid, (x, y, width, height)):
                    continue
                if not blit(mem, 0, 0, width, height, dc, x, y, 0x40CC0020):
                    raise RuntimeError("BitBlt")
                gdi.GdiFlush()
                if clear_above(bg, host.pid, (x, y, width, height)):
                    samples.append((clock()-start, bytes(pixels)))
        finally:
            if host.poll() is None:
                host.terminate()
                host.wait()
            select(mem, prev)
            delete(image)
            delete_dc(mem)
            release(None, dc)
            destroy(bg)
    if host.returncode or 'hidden' not in (destination/'tour.txt').read_text():
        raise RuntimeError('incomplete test host')
    return width, height, samples


def measure(ffmpeg, destination, width, height, samples):
    rows, frames = [], []
    for t, raw in samples:
        blue = raw[::4]
        # Require an unbroken solid backplate on all four edges.
        border = blue[:width]+blue[-width:]+blue[::width]+blue[width-1::width]
        if max(border)-min(border)>2 or min(border)<60:
            continue
        mask = blue.translate(bytes([1]*45+[0]*211))
        if 1 not in mask:
            continue
        top, bot = mask.index(1)//width, mask.rindex(1)//width
        bands = [mask[y*width:(y+1)*width] for y in range(top,bot+1)]
        l = min(row.index(1) for row in bands if 1 in row)
        r = max(row.rindex(1) for row in bands if 1 in row)
        rows.append([len(rows), round(t*1000), l, top, r-l+1, bot-top+1,
                     (l+r+1-width)/2, bands[-1].count(1)])
        frames.append(raw)
    print('frames', len(frames), 'size', width, height)
    if len(frames) < 20:
        raise RuntimeError("probe obscured or recording unavailable")
    with (destination/'frames.csv').open('w', newline='') as f:
        out = csv.writer(f)
        out.writerow(['index', 'ms', 'left', 'top', 'width', 'height', 'center_dx', 'bottom_span'])
        out.writerows(rows)
    print('max center drift', max(abs(r[6]) for r in rows), 'max bottom span', max(r[7] for r in rows))
    # Preserve each captured frame for the contact sheet. A second encode
    # samples by wall time to retain the actual playback speed.
    args = [ffmpeg, '-v', 'error', '-y', '-f', 'rawvideo', '-s', f'{width}x{height}',
            '-pix_fmt', 'bgra', '-r', '60', '-i', '-', '-an', '-c:v', 'libx264',
            '-crf', '12', '-pix_fmt', 'yuv420p']
    for name in ('frames', 'replay'):
        with subprocess.Popen([*args, str(destination/(name+'.mp4'))], stdin=subprocess.PIPE) as proc:
            if name == 'frames':
                for raw in frames:
                    proc.stdin.write(raw)
            else:
                idx = 0
                for sample in range(round((rows[-1][1]-rows[0][1])*0.06)+1):
                    t = sample * 1000/60
                    while idx+1 < len(rows) and rows[idx+1][1] <= t+rows[0][1]:
                        idx += 1
                    proc.stdin.write(frames[idx])
            proc.stdin.close()
            if proc.wait():
                raise RuntimeError("encode")
    # Keep the recording on failure for visual diagnosis. The last opaque
    # row of a rounded island should never span its complete bounding box.
    if max(abs(row[6]) for row in rows) > 1 or len({row[3] for row in rows}) > 1:
        raise AssertionError("the top centre moved during the tour")
    if any(row[7] >= row[4]-2 for row in rows):
        raise AssertionError("flat bottom edge during collapse")
    if max(row[4] for row in rows) <= rows[0][4]*2 or abs(rows[-1][4]-rows[0][4]) > 2:
        raise AssertionError("did not capture a complete expand/collapse cycle")


if __name__ == '__main__':
    exe, ffmpeg, destination = (Path(name).resolve() for name in sys.argv[1:])
    if exe.name != 'island_window.exe' or not exe.parent.name.startswith('island-window-'):
        raise RuntimeError('expected the dedicated island probe')
    destination.mkdir(exist_ok=False, parents=True)
    measure(str(ffmpeg), destination, *record(exe, destination))
