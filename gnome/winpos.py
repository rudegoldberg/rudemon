# X11 window position for rudemon-gnome, since GTK4 can't read or set it.
#   python3 winpos.py get XID        prints "X Y"
#   python3 winpos.py set XID X Y
import sys

from Xlib import display

d = display.Display()
win = d.create_resource_object('window', int(sys.argv[2]))
if sys.argv[1] == 'get':
    c = win.translate_coords(d.screen().root, 0, 0)  # root's origin in the window's coordinates
    print(-c.x, -c.y)
else:
    win.configure(x=int(sys.argv[3]), y=int(sys.argv[4]))
    d.sync()
