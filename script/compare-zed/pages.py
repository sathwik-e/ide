# pages.py <run folder>...: when each page reached the screen, beside what the log says
import sys,re
from bisect import bisect_right
for D in sys.argv[1:]:
  E=[float(m[1]) for m in (re.match(r"([\d.]+) frame duration",l) for l in open(D+'/frames.txt')) if m]
  r=[l.split() for l in open(D+'/pages.txt')]; v=[]
  for n,x,at in r:
    at=float(at); j=bisect_right(E,at); v.append((999. if x=='missed' else float(x),(E[j]-at)*1000 if j<len(E) else 999.,n))
  s=sorted(a for a,_,_ in v); g=sorted(b for _,b,_ in v)
  print(D.split('/')[-1],len(v),'shown: median %.1f p95 %.1f slowest %.1f | logged: median %.1f p95 %.1f slowest %.1f'%(s[40],s[75],s[-1],g[40],g[75],g[-1]))
  print('   slowest shown',[(n,round(a,1),'log %.1f'%b) for a,b,n in sorted(v)[::-1][:4]]); print('   slowest logged',[(n,'log %.1f'%b,round(a,1)) for a,b,n in sorted(v,key=lambda t:-t[1])[:4]])
