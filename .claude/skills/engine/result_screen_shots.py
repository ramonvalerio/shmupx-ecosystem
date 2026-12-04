"""Screenshots of the ranked result screen in a small engine window, before and during the coin spin.

Usage: python result_screen_shots.py <engine dir (dist/teste)> <plugins copy> <roms dir> <output dir> <rom> <bgfx|gdi>

The plugins copy needs a hook in shmupx/init.lua that opens the result screen, right after the
register_frame_done of caravana.draw (a frame notifier: calling show_result from register_periodic
before the machine runs crashes the engine):

    local frames = 0
    test_hook = emu.add_machine_frame_notifier(function ()
        frames = frames + 1
        if frames == 240 then caravana.show_result('fim_de_jogo') end
    end)

Writes shot<N>.png and a contact sheet (sheet.png). The window is captured with PrintWindow, so it
may be covered by other windows. Output goes to the D: drive.
"""
import ctypes, json, os, subprocess, sys, threading, time
from ctypes import wintypes
from PIL import Image

engine_dir, plugins, roms, work, game, video = sys.argv[1:7]
user32, gdi32 = ctypes.windll.user32, ctypes.windll.gdi32
user32.SetProcessDPIAware()
for fn in (user32.GetWindowDC, gdi32.CreateCompatibleDC, gdi32.CreateCompatibleBitmap, gdi32.SelectObject):
    fn.restype = ctypes.c_void_p
user32.GetWindowDC.argtypes = [wintypes.HWND]
gdi32.CreateCompatibleDC.argtypes = [ctypes.c_void_p]
gdi32.CreateCompatibleBitmap.argtypes = [ctypes.c_void_p, ctypes.c_int, ctypes.c_int]
gdi32.SelectObject.argtypes = [ctypes.c_void_p, ctypes.c_void_p]
gdi32.DeleteObject.argtypes = [ctypes.c_void_p]
gdi32.DeleteDC.argtypes = [ctypes.c_void_p]
user32.PrintWindow.argtypes = [wintypes.HWND, ctypes.c_void_p, wintypes.UINT]
user32.ReleaseDC.argtypes = [wintypes.HWND, ctypes.c_void_p]
gdi32.GetDIBits.argtypes = [ctypes.c_void_p, ctypes.c_void_p, wintypes.UINT, wintypes.UINT, ctypes.c_void_p, ctypes.c_void_p, wintypes.UINT]


def window_of(pid):
    found = []

    @ctypes.WINFUNCTYPE(wintypes.BOOL, wintypes.HWND, wintypes.LPARAM)
    def visit(hwnd, _):
        owner = wintypes.DWORD()
        user32.GetWindowThreadProcessId(hwnd, ctypes.byref(owner))
        rect = wintypes.RECT()
        user32.GetClientRect(hwnd, ctypes.byref(rect))
        if owner.value == pid and user32.IsWindowVisible(hwnd) and rect.right > 200:
            found.append(hwnd)
        return True

    user32.EnumWindows(visit, 0)
    return found[0] if found else None


class Header(ctypes.Structure):
    _fields_ = [("size", wintypes.DWORD), ("width", wintypes.LONG), ("height", wintypes.LONG), ("planes", wintypes.WORD),
                ("bits", wintypes.WORD), ("compression", wintypes.DWORD), ("image_size", wintypes.DWORD),
                ("x_ppm", wintypes.LONG), ("y_ppm", wintypes.LONG), ("used", wintypes.DWORD), ("important", wintypes.DWORD)]


def capture(hwnd):
    rect = wintypes.RECT()
    user32.GetWindowRect(hwnd, ctypes.byref(rect))
    w, h = rect.right - rect.left, rect.bottom - rect.top
    source = user32.GetWindowDC(hwnd)
    memory = gdi32.CreateCompatibleDC(source)
    bitmap = gdi32.CreateCompatibleBitmap(source, w, h)
    gdi32.SelectObject(memory, bitmap)
    user32.PrintWindow(hwnd, memory, 2)  # PW_RENDERFULLCONTENT
    header = Header(ctypes.sizeof(Header), w, -h, 1, 32, 0, 0, 0, 0, 0, 0)
    pixels = ctypes.create_string_buffer(w * h * 4)
    gdi32.GetDIBits(memory, bitmap, 0, h, pixels, ctypes.byref(header), 0)
    gdi32.DeleteObject(bitmap)
    gdi32.DeleteDC(memory)
    user32.ReleaseDC(hwnd, source)
    return Image.frombuffer("RGB", (w, h), pixels.raw, "raw", "BGRX", 0, 1)


os.makedirs(work, exist_ok=True)
args = [os.path.join(engine_dir, "shmupx-engine.exe"), game, "-rompath", roms, "-skip_gameinfo", "-window",
        "-nomaximize", "-resolution", "800x600", "-video", video, "-sound", "none",
        "-cfg_directory", os.path.join(work, "cfg"), "-nvram_directory", os.path.join(work, "nvram"),
        "-snapshot_directory", os.path.join(work, "snap"), "-pluginspath", plugins, "-plugin", "shmupx", "-shmupx_ranked"]
env = dict(os.environ, SHMUPX_IDIOMA="pt")
proc = subprocess.Popen(args, cwd=engine_dir, env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
lines = []
shown = threading.Event()


def read():
    for raw in proc.stdout:
        line = raw.decode("utf-8", "replace").rstrip()
        lines.append(line)
        if '"ev":"result"' in line:
            shown.set()


threading.Thread(target=read, daemon=True).start()
shots = []
try:
    if not shown.wait(40):
        raise SystemExit("no result screen:\n" + "\n".join(lines[-30:]))
    time.sleep(0.7)
    hwnd = window_of(proc.pid)
    shots.append(("before", capture(hwnd)))
    proc.stdin.write(b"coin_spin\n")
    proc.stdin.flush()
    started = time.monotonic()
    for at in (0.12, 0.3, 0.5, 0.75, 1.0, 1.28, 1.55, 2.6, 3.6):
        time.sleep(max(0, at - (time.monotonic() - started)))
        stamp = time.monotonic() - started
        shots.append((f"{stamp:.2f}s", capture(hwnd)))
    proc.stdin.write(b"sair\n")
    proc.stdin.flush()
    time.sleep(0.5)
    proc.stdin.close()
    proc.wait(timeout=20)
finally:
    if proc.poll() is None:
        proc.kill()
        print("killed the engine")

from PIL import ImageDraw
cell = 400
sheet = Image.new("RGB", (cell * 5, 2 * 320), (255, 0, 255))
for i, (label, shot) in enumerate(shots):
    shot.save(os.path.join(work, f"shot{i}.png"))
    small = shot.copy()
    small.thumbnail((cell - 4, 300))
    x, y = (i % 5) * cell, (i // 5) * 320
    sheet.paste(small, (x, y + 18))
    ImageDraw.Draw(sheet).text((x + 4, y + 3), label, fill=(255, 255, 255))
sheet.save(os.path.join(work, "sheet.png"))
print("\n".join(line for line in lines if "SHMUPX" in line or "rror" in line))
