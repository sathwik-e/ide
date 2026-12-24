"""threeway.py <folder> <name>...: the middle of each contender's runs, from
<folder>/<name>-<round>/. A run counts only if it ended in front and no more
than two keys were missed."""
import sys, glob, os
from statistics import median
root, names = sys.argv[1], sys.argv[2:]
def col(p): return [l.split() for l in open(p)]
def run(d):
    n = {l.split()[0]: l.split()[1:] for l in open(d + '/numbers.txt')}; out = {}; count = {'idle_cpu': 10}
    unit = {'KB': 1 / 1024, 'MB': 1, 'GB': 1024}
    out['Start to window (ms)'] = (float(open(d + '/window').read()) - float(open(d + '/t0').read())) * 1000
    for f, k in (('typed', 'Typed letter on screen'), ('pages', 'Page on screen')):
        rows = [r[-2] for r in col(f'{d}/{f}.txt')]; count['page_cpu'] = len(rows); v = sorted(float(x) for x in rows if x != 'missed')
        assert len(rows) - len(v) <= 2, (d, f, 'missed', len(rows) - len(v))
        out[k + ', median (ms)'] = median(v); out[k + ', slowest 5% (ms)'] = v[int(len(v) * .95)]
    for k, t in (('type_cpu', 'CPU for the whole typing test (ms)'), ('typed_cpu', 'CPU for it and the 3 s after (ms)'), ('slow_cpu', 'CPU for it at half the speed and the 3 s after (ms)'), ('page_cpu', 'CPU per page (ms)'), ('idle_cpu', 'CPU while idle, per second (ms)')):
        if k in n: out[t] = (float(n[k][0]) - float(n[k][1])) / count.get(k, 1)
    out['Memory, whole app (MB)'] = float(n['memory'][0]) * unit[n['memory'][1]]; out['Processes'] = float(n['processes'][0])
    return out
R = {n: [run(d) for d in sorted(glob.glob(f'{root}/{n}-[0-9]')) if os.path.exists(d + '/ok')] for n in names}
print('| Measure | ' + ' | '.join(f'{n} ({len(R[n])})' for n in names) + ' |\n|---|' + '---|' * len(names))
for k in R[names[0]][0]:
    print(f'| {k} | ' + ' | '.join('%.4g (%s)' % (median(r[k] for r in R[n]), ', '.join('%.4g' % r[k] for r in R[n])) for n in names) + ' |')
