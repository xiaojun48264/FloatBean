"""One authorized monitor per process. No files or screenshot URI fallback."""
import os
import secrets
import struct
import sys

import gi

out = sys.stdout.buffer


def ready():
    out.write(b"R")
    out.flush()
    if sys.stdin.buffer.read(1) != b"G":
        raise SystemExit(1)


def emit(w, h, stride, pixels):
    if not (0 < w * h <= 33554432 and stride >= 4 * w):
        raise ValueError("invalid frame")
    out.write(struct.pack("<II", w, h))
    data = memoryview(pixels)
    if stride == w * 4:
        out.write(data[:stride * h])
    else:
        for row in range(h):
            out.write(data[row * stride:row * stride + w * 4])
    out.flush()


def x11():
    os.environ.update(GDK_BACKEND="x11", GDK_SCALE="1")
    gi.require_version("Gdk", "3.0")
    from gi.repository import Gdk
    display = Gdk.Display.get_default()
    pointer = display.get_default_seat().get_pointer()
    screen, x, y = pointer.get_position()
    monitor = display.get_monitor_at_point(x, y)
    bounds = monitor.get_geometry()
    ready()
    image = Gdk.pixbuf_get_from_window(screen.get_root_window(), bounds.x, bounds.y,
                                       bounds.width, bounds.height)
    if not image.get_has_alpha():
        image = image.add_alpha(False, 0, 0, 0)
    if (image.get_width(), image.get_height()) != (bounds.width, bounds.height):
        raise ValueError("display changed")
    emit(bounds.width, bounds.height, image.get_rowstride(), image.get_pixels())


def portal():
    gi.require_version("Gst", "1.0")
    from gi.repository import Gio, GLib, Gst
    Gst.init(None)
    bus = Gio.bus_get_sync(Gio.BusType.SESSION, None)
    service = "org.freedesktop.portal.Desktop"
    root = "/org/freedesktop/portal/desktop"
    endpoint = (service, root, "org.freedesktop.portal.ScreenCast")
    flags = Gio.DBusCallFlags.NONE
    variant = GLib.Variant

    def request(method, signature, *args):
        token = "fb" + secrets.token_hex(12)
        args[-1]["handle_token"] = variant("s", token)
        sender = bus.get_unique_name()[1:].replace(".", "_")
        path = f"{root}/request/{sender}/{token}"
        responses = []

        def response(_bus, _sender, _path, _iface, _signal, params):
            responses.append(params.unpack())

        sub = bus.signal_subscribe(service, "org.freedesktop.portal.Request",
                                   "Response", path, None, Gio.DBusSignalFlags.NONE, response)
        try:
            reply = bus.call_sync(*endpoint, method, variant(signature, args),
                                  None, flags, 5000, None)
            if reply.unpack()[0] != path:
                raise RuntimeError("unexpected request")
            while not responses:
                GLib.MainContext.default().iteration(True)
            code, result = responses[0]
            if code == 1:
                out.write(b"C")
                out.flush()
                raise SystemExit(0)
            if code:
                raise RuntimeError("portal refused")
            return result
        finally:
            bus.signal_unsubscribe(sub)

    session = request("CreateSession", "(a{sv})", {
        "session_handle_token": variant("s", "fb" + secrets.token_hex(12))
    })["session_handle"]
    request("SelectSources", "(oa{sv})", session, {"types": variant("u", 1),
                                                  "multiple": variant("b", False)})
    streams = request("Start", "(osa{sv})", session, "", {})["streams"]
    [(node, _)] = streams
    reply, descriptors = bus.call_with_unix_fd_list_sync(
        *endpoint, "OpenPipeWireRemote", variant("(oa{sv})", (session, {})),
        None, flags, 5000, None, None)
    fd = descriptors.get(reply.unpack()[0])
    pipeline = Gst.parse_launch(
        f"pipewiresrc fd={fd} path={int(node)} ! videoconvert ! video/x-raw,format=RGBA "
        "! appsink name=sink sync=false max-buffers=1 drop=true")
    ready()
    try:
        pipeline.set_state(Gst.State.PLAYING)
        sample = pipeline.get_by_name("sink").emit("try-pull-sample", 900 * Gst.MSECOND)
        caps = sample.get_caps().get_structure(0)
        w, h = caps.get_value("width"), caps.get_value("height")
        buf = sample.get_buffer()
        if buf.get_size() != w * h * 4:
            raise ValueError("unexpected buffer layout")
        emit(w, h, w * 4, buf.extract_dup(0, buf.get_size()))
    finally:
        pipeline.set_state(Gst.State.NULL)
        os.close(fd)


if __name__ == "__main__":
    {"x11": x11, "portal": portal}[sys.argv[1]]()
