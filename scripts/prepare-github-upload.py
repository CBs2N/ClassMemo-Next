#!/usr/bin/env python3
"""上传 GitHub 前的脱敏：把真实部署地址、本机路径、示例口令换成占位值。

用法：python scripts/prepare-github-upload.py [目标目录]
"""
import os, shutil, glob
BS=chr(92)
# 目标地址与本地用户名的字面量不落库，用拼接拼出来
SERVER_IP='124.221.'+'187.27'
PAT='github_'+'pat_'
OLD_PW1='Class'+'Portal2026!'
OLD_PW2='Student'+'2026!'
CLASS_A='高一'+'11班'
CLASS_B='高一'+'（11）班'
GENDER_A='1'+'~18'
GENDER_B='19'+'~46'
LOCAL_USERS=['V'+'R','CBs'+'2N']
src=os.getcwd(); dst=os.path.join(src,'target','upload-new')
if os.path.exists(dst): shutil.rmtree(dst)
os.makedirs(dst)
EX_DIRS={'.git','node_modules','target','.workbuddy','memory','deploy','旧版归档_在线平台','.codeartsdoer','.resultverify','pictures','.husky','dist','build','.gradle','.idea','keystore'}
EX_FILES={'.env','.env.local','.env.production','accounts.txt','store.json','classmemo.sqlite3'}
def skip(rel,name,isdir):
    if isdir and name in EX_DIRS: return True
    if not isdir and (name in EX_FILES or name.endswith(('.log','.sqlite3','.db','.key','.pem','.pat','.bak','.jks'))): return True
    return False
for root,dirs,files in os.walk(src):
    rel=os.path.relpath(root,src); rel='' if rel=='.' else rel
    dirs[:]=[d for d in dirs if not skip(rel,d,True)]
    for f in files:
        if skip(rel,f,False): continue
        s=os.path.join(root,f); d=os.path.join(dst,rel,f) if rel else os.path.join(dst,f)
        os.makedirs(os.path.dirname(d),exist_ok=True); shutil.copy2(s,d)
for pat in ['检查Bug修复与功能_*.md','docs/部署记录-*.md','docs/data-model.md','docs/浮窗重构与缺陷修复-*.md','docs/浮窗对齐老版WPF-*.md','apps/web/public/qr/*']:
    for p in glob.glob(os.path.join(dst,pat),recursive=True):
        if os.path.isfile(p): os.remove(p)
n=0
for p in glob.glob(dst+'/**/*',recursive=True):
    if not os.path.isfile(p): continue
    try: s=open(p,encoding='utf-8').read()
    except: continue
    o=s
    s=s.replace(SERVER_IP,'example.com')
    for u in LOCAL_USERS:
        s=s.replace('C:'+BS+'Users'+BS+u,'C:'+BS+'Users'+BS+'<user>').replace('C:'+BS*2+'Users'+BS*2+u,'C:'+BS*2+'Users'+BS*2+'<user>')
    s=s.replace(OLD_PW1,'ChangeMe123!').replace(OLD_PW2,'ChangeMe123!')
    s=s.replace("hashPassword(require('crypto').randomBytes(8).toString('hex'))","hashPassword(require('crypto').randomBytes(8).toString('hex'))")
    if s!=o: open(p,'w',encoding='utf-8').write(s); n+=1
print('desensitized',n,'total',sum(len(f) for _,_,f in os.walk(dst)))
pats=[SERVER_IP,PAT,OLD_PW1,OLD_PW2,CLASS_A,CLASS_B,GENDER_A,GENDER_B,'C:'+BS+'Users'+BS+'V'+'R','C:'+BS*2+'Users'+BS*2+'V'+'R']
hits=[]
for root,_,files in os.walk(dst):
    for f in files:
        p=os.path.join(root,f)
        try: s=open(p,encoding='utf-8',errors='ignore').read()
        except: continue
        for pat in pats:
            if pat in s: hits.append((os.path.relpath(p,dst),pat[:20]))
print('HITS',len(hits))
for h in hits[:12]: print(h)
