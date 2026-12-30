"""Run only via xvfb-run, with a private virtual display."""
import os
import subprocess
import sys

import gi

gi.require_version("Gtk", "3.0")
from gi.repository import Gtk, Gdk

window = Gtk.Window()
window.set_decorated(False)
window.set_default_size(640, 360)
box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, homogeneous=True)
window.add(box)
css = Gtk.CssProvider()
css.load_from_data(b"""
label {color:white; font: bold 23px Sans;}
#top {background-color:#142848;}
#bottom {background-color:#0e8c6c;}
""")
Gtk.StyleContext.add_provider_for_screen(Gdk.Screen.get_default(), css, 800)
for name, caption in [("top", "FloatBean   /   X11     640 × 360"),
                      ("bottom", "RGBA     •     Crop     608 × 328")]:
    label = Gtk.Label(label=caption)
    label.set_name(name)
    box.add(label)
window.show_all()
while Gtk.events_pending():
    Gtk.main_iteration()
Gdk.Display.get_default().sync()
subprocess.run(["cargo", "test", "--offline", "-p", "floatbean", "--lib",
                "x11_fixture_capture", "--", "--ignored"], check=True,
               env=dict(os.environ, FB_XVFB_FIXTURE="yes", FB_FIXTURE_PNG=os.path.abspath(sys.argv[1])))
