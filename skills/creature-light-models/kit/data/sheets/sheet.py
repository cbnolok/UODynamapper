
import json,sys,os
from PIL import Image,ImageDraw,ImageFont
F=os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))),'frames')
def load(clip,view,slot=0):
    m=json.load(open(f'{F}/{clip}/manifest.json'))
    v=[v for v in m['views'] if v['direction']==view][0]
    s=[s for s in v['slots'] if s['status']=='present'][slot]
    im=Image.open(f'{F}/{clip}/'+s['png']).convert('RGBA'); return im
BG=(96,104,72)
def cell(im,scale,w,h):
    im=im.resize((im.width*scale,im.height*scale),Image.NEAREST)
    c=Image.new('RGB',(w,h),BG); c.paste(im,((w-im.width)//2,h-im.height-6),im); return c
def sheet(rows,views,out,scale=2,w=330,h=330):
    W=w*len(views)*2; H=(h+18)*len(rows)
    S=Image.new('RGB',(W,H),(30,30,30)); d=ImageDraw.Draw(S)
    for r,(name,cc,ec) in enumerate(rows):
        for k,v in enumerate(views):
            for j,c in enumerate((cc,ec)):
                try: im=load(c,v)
                except Exception as e: continue
                x=(k*2+j)*w; y=r*(h+18)
                S.paste(cell(im,scale,w,h),(x,y+18))
                d.text((x+4,y+3),f'{name} {"Classic" if j==0 else "Enhanced"} dir {v}  {im.width}x{im.height}',fill=(255,255,255))
    S.save(out)
A=[('ogre','cc-ogre-17','ec-ogre-25'),('orc','cc-orc-17','ec-orc-25'),('troll','cc-troll-17','ec-troll-25'),('ettin','cc-ettin-17','ec-ettin-25')]
B=[('lizardman','cc-lizardman-17','ec-lizardman-25'),('lich','cc-lich-17','ec-lich-25'),('human','cc-human-4','ec-human-25'),('humanf','cc-humanf-4','ec-humanf-25')]
C=[('horse','cc-horse-2','ec-horse-25'),('bear','cc-bear-2','ec-bear-25'),('wolf','cc-wolf-2','ec-wolf-25'),('cow','cc-cow-2','ec-cow-25')]
D=[('daemon','cc-daemon-17','ec-daemon-25'),('dragon','cc-dragon-17','ec-dragon-25'),('gargoyle','cc-gargoyle4-17','ec-gargoyle4-25'),('wyrm','cc-wyrm-17','ec-wyrm-25')]
for n,r,s,w,h in (('A',A,3,320,330),('B',B,3,320,330),('C',C,3,360,300),('D',D,2,520,470)): sheet(r,(3,4) if n!='D' else (3,),os.path.join(os.path.dirname(os.path.abspath(__file__)),f'sheet-{n}.png'),s,w,h)
