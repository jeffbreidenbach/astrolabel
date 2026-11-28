# Simulates a phone photo of jigsaw pieces cut from screen/pillars.png (the
# origin-0,0 Webb chart): one piece in the middle, two others moved and turned,
# on a table. Usage: python3 tools/jigsaw.py out/jigsaw.png [seed]
# Then: astrolabe region out/jigsaw.png out/jigsaw-region.png
import sys, numpy as np
from PIL import Image, ImageDraw, ImageFilter
rng=np.random.default_rng(int(sys.argv[2]) if len(sys.argv)>2 else 1)
chart=Image.open('screen/pillars.png').convert('RGB').crop((840,0,840+2160,2160))   # 360x360 cells of 6 px, origin 0,0
W,H=1100,800
# table: warm grey with texture
t=rng.normal(0,1,(H//8,W//8)); t=np.kron(t,np.ones((8,8)))
table=np.stack([150+12*t,128+10*t,105+8*t],-1)
canvas=Image.fromarray(np.clip(table,0,255).astype(np.uint8)).filter(ImageFilter.GaussianBlur(3))
def piece(x0,y0,size):
    p=chart.crop((x0,y0,x0+size,y0+size)).convert('RGBA')
    m=Image.new('L',(size,size),0); d=ImageDraw.Draw(m)
    # wavy-edged blob: polygon with jitter
    n=40; ang=np.linspace(0,2*np.pi,n,endpoint=False); c=size/2
    r=c*0.92+c*0.06*np.sin(ang*4+rng.uniform(0,6))+rng.normal(0,c*0.015,n)
    d.polygon([(c+r[k]*np.cos(ang[k]), c+r[k]*np.sin(ang[k])) for k in range(n)],fill=255)
    p.putalpha(m); return p
def place(p,cx,cy,rot):
    q=p.rotate(rot,resample=Image.BICUBIC,expand=True)
    canvas.paste(q,(int(cx-q.width/2),int(cy-q.height/2)),q)
# piece A (centre, decoded): chart cells around (150,150)
place(piece(150*6-240,150*6-240,480),W/2,H/2,0)
# piece B: elsewhere in the chart, rotated, to the right with a gap
place(piece(60*6,250*6,420),W/2+470,H/2-60,28)
# piece C: neighbour of A in the chart (cells right of A) but placed off-grid below-left, rotated slightly
place(piece(190*6,150*6-200,400),W/2-430,H/2+190,-9)
img=canvas
# mild perspective (phone tilt), then camera blur and noise, scale to ~5 px/cell
img=img.transform(img.size,Image.PERSPECTIVE,(1.0,0.06,-30, 0.02,1.0,-20, 0.00005,0.00006),resample=Image.BICUBIC)
img=img.resize((int(W*0.85),int(H*0.85)),Image.LANCZOS).filter(ImageFilter.GaussianBlur(0.8))
a=np.asarray(img).astype(float)+rng.normal(0,4,(img.height,img.width,3))
Image.fromarray(np.clip(a,0,255).astype(np.uint8)).save(sys.argv[1])
