"""Settings executed by dmgbuild, with paths supplied by package-dmg.sh."""
import os

app = defines["app"]
format = "UDZO"
filesystem = "HFS+"
size = "125M"
files = [app]
symlinks = {"Applications": "/Applications"}
icon = os.path.join(app, "Contents", "Resources", "icon.icns")
background = defines["artwork"]
window_rect = ((160, 120), (640, 340))
icon_locations = {os.path.basename(app): (154, 158), "Applications": (486, 158)}
icon_size = 112
text_size = 14
default_view = "icon-view"
show_status_bar = show_toolbar = show_sidebar = False
