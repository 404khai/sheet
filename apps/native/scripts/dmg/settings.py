# The disk image window, read by dmgbuild from ../bundle-macos.sh.
# Icon positions are icon centers and match the two frames in background.html.
import os

here = defines["here"]  # noqa: F821 (dmgbuild provides `defines`)
app = defines["app"]  # noqa: F821

format = "UDZO"
# Leave Sheet.app's extension alone: hiding it writes Finder info that breaks the strict signature check.
files = [app]
symlinks = {"Applications": "/Applications"}

# dmgbuild pairs this with background@2x.png for Retina screens.
background = os.path.join(here, "background.png")
# The height includes Finder's title bar.
window_rect = ((200, 160), (720, 472))
icon_size = 128
text_size = 13
icon_locations = {"Sheet.app": (178, 212), "Applications": (542, 212)}
