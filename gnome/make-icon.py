# Draws the rasta app icon from the pixel grid below: python3 gnome/make-icon.py gnome/rudemon.svg
import sys
P = {'K':'#1a1a1a','R':'#d62828','Y':'#f7c600','G':'#1f9e3a','S':'#6a4324','s':'#452a14',
     'D':'#1c120c','d':'#3a281c','W':'#e8eef5','L':'#0d0d10','M':'#1f0d08'}
def face(f): return "...KDdDdK"+f+"KdDdDK..."
rows = ["................................",
"................................",
"..........KKKKKKKKKKKK..........",
"........KKRRRRRRRRRRRRKK........",
"......KKRRRRRRRRRRRRRRRRKK......",
".....KRRRRRRRRRRRRRRRRRRRRK.....",
"....KYYYYYYYYYYYYYYYYYYYYYYK....",
"...KYYYYYYYYYYYYYYYYYYYYYYYYK...",
"...KYYYYYYYYYYYYYYYYYYYYYYYYK...",
"...KGGGGGGGGGGGGGGGGGGGGGGGGK...",
"...KGGGGGGGGGGGGGGGGGGGGGGGGK...",
"....KKKKKKKKKKKKKKKKKKKKKKKK....",
face("SKKSSSSSSSSKKS"),
face("SSSKKSSSSKKSSS"),
face("LLLLLLLLLLLLLL"),
face("SLLLLLSSLLLLLS"),
face("SSLLLSSSSLLLSS"),
face("SSSSSSssSSSSSS"),
face("SSSSSssssSSSSS"),
face("SSSSSSSSSSSMSS"),
face("SSSSMMMMMMMSSS"),
face("SSSMSSSSSSSSSS"),
face("SSSSSSSSSSSSSS"),
"...KDdDdKKSSSSSSSSSSSSKKdDdDK...",
"...KDdDdK.KKSSSSSSSSKK.KdDdDK...",
"...KDdDdK...KKKKKKKK...KdDdDK...",
"...KDdDdK..............KdDdDK...",
"...KDdDdK..............KdDdDK...",
"....KDdK................KdDK....",
"....KKKK................KKKK....",
"................................",
"................................",
]
assert len(rows)==32 and all(len(r)==32 for r in rows), [i for i,r in enumerate(rows) if len(r)!=32]
out=['<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 32" width="128" height="128" shape-rendering="crispEdges">']
for y,r in enumerate(rows):
    x=0
    while x<32:
        c=r[x]; n=1
        while x+n<32 and r[x+n]==c: n+=1
        if c!='.': out.append(f'<rect x="{x}" y="{y}" width="{n}" height="1" fill="{P[c]}"/>')
        x+=n
out.append('</svg>')
open(sys.argv[1],'w').write('\n'.join(out)+'\n')
