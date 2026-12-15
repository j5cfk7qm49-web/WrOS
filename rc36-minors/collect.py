"""Collect unresolved/owner-resolved CodeRabbit findings for rc36 PRs. Re-runnable.
Usage: python -I collect.py OUTDIR PR [PR...]"""
import json, re, subprocess, sys, os, collections
out, prs = sys.argv[1], [int(p) for p in sys.argv[2:]]
R = 'j5cfk7qm49-web/WrOS'
Q = '''query($pr:Int!,$endCursor:String){repository(owner:"j5cfk7qm49-web",name:"WrOS"){pullRequest(number:$pr){headRefOid state reviewThreads(first:50,after:$endCursor){pageInfo{hasNextPage endCursor} nodes{isResolved isOutdated resolvedBy{login} path line originalLine comments(first:1){nodes{author{login} body url}} last:comments(last:4){nodes{author{login} body createdAt}}}}}}}'''
def gh(*a):
    return subprocess.run(['gh', *a], capture_output=True, text=True, encoding='utf-8', check=True).stdout
def strip(b):
    b = re.sub(r'<details>\s*<summary>\s*(🧩 Analysis chain|🤖 Prompt for AI Agents|🏁 Script executed|📝 Committable suggestion|🪛 [^<]*|🔇 Additional comments|🧰 Additional context|📜 Review details|⛔ Files ignored)[\s\S]*?</details>', '', b)
    b = re.sub(r'<!--[\s\S]*?-->', '', b)
    b = re.sub(r'</?(details|summary|blockquote|sub|picture|source|img|a)[^>]*>', '', b)
    return re.sub(r'\n{3,}', '\n\n', b).strip()
def sev_title(b):
    t = re.sub(r'<[^>]*>', '', b)
    m = re.search(r'\b(Critical|Major|Minor|Trivial|Nitpick)\*\*', t)
    titles = re.findall(r'\*\*([^*\n]{8,220})\*\*', t)
    title = next((x for x in titles if not re.match(r'(Functional|Quick win|Heavy lift|Security|Maintain|Performance|Data|Stability|Accessibility|Documentation|Correctness|Test)', x)), '')
    return (m.group(1) if m else '?'), title
dec = json.JSONDecoder(); items = []; heads = {}; review_bodies = []
for pr in prs:
    s = gh('api', 'graphql', '--paginate', '-F', f'pr={pr}', '-f', f'query={Q}').strip(); i = 0
    while i < len(s):
        obj, j = dec.raw_decode(s, i); i = j
        while i < len(s) and s[i].isspace(): i += 1
        p = obj['data']['repository']['pullRequest']; heads[pr] = (p['headRefOid'][:8], p['state'])
        for t in p['reviewThreads']['nodes']:
            c = (t['comments']['nodes'] or [None])[0]
            if not c or 'coderabbit' not in c['author']['login']: continue
            owner_res = t['isResolved'] and 'coderabbit' not in ((t['resolvedBy'] or {}).get('login') or '')
            if t['isResolved'] and not owner_res: continue
            sev, title = sev_title(c['body'])
            replies = [dict(a=r['author']['login'], at=r['createdAt'][:10], body=strip(r['body'])[:1200]) for r in t['last']['nodes'][1:] if r['body'] != c['body']]
            n = sum(1 for x in items if x['pr'] == pr) + 1
            items.append(dict(id=f'CR{pr}-{n:03d}', pr=pr, kind='thread', sev=sev,
                state='resolved-by-owner-account' if owner_res else ('outdated' if t['isOutdated'] else 'open'),
                path=t['path'], line=t['line'] or t['originalLine'], title=title, url=c['url'], body=strip(c['body']), replies=replies))
    # Review bodies: outside-diff and nitpick findings live here.
    rvs = [json.loads(l) for l in gh('api', '--paginate', f'repos/{R}/pulls/{pr}/reviews', '--jq', '.[]|{u:.user.login,b:.body,id:.id,at:.submitted_at}').splitlines() if l.strip()]
    for rv in rvs:
        if 'coderabbit' not in rv['u'] or not rv['b']: continue
        b = rv['b']
        for m in re.finditer(r'^###\s+([^\n]*?)\s*\((\d+)\)\s*$', b, re.M):
            sec = m.group(1)
            if not re.search(r'outside|additional|nitpick|duplicate', sec, re.I): continue
            nxt = re.search(r'^###\s', b[m.end():], re.M)
            chunk = b[m.end(): m.end() + nxt.start()] if nxt else b[m.end():]
            for f in re.finditer(r'<summary>(?:(?!</summary>)[\s\S])*?alt="(Critical|Major|Minor|Trivial|Nitpick)"(?:(?!</summary>)[\s\S])*?<strong>([\s\S]*?)</strong></summary>\s*<div><code>([^<]*)</code>(?:, lines? <code>([^<]*)</code>)?[^\n]*</div>\s*<div>([\s\S]*?)</div>', chunk):
                n = sum(1 for x in review_bodies if x['pr'] == pr) + 1
                review_bodies.append(dict(id=f'RB{pr}-{n:03d}', pr=pr, kind='review-body', section=sec, review=rv['id'], at=(rv['at'] or '')[:10], sev=f.group(1),
                    title=re.sub(r'<[^>]*>', '', f.group(2)).strip(), path=f.group(3), line=f.group(4), body=re.sub(r'<[^>]*>', '', f.group(5)).strip()))
        for m in re.finditer(r'alt="Outside diff"', b):
            chunk = b[m.end(): m.end() + 200000]
            stop = re.search(r'alt="(?!Outside diff)[A-Z][a-z]+ ?[a-z]*"[^>]*/></picture></sub> \d+</summary>', chunk)
            if stop: chunk = chunk[:stop.start()]
            for f in re.finditer(r'<li><div><strong>([\s\S]*?)</strong></div>\s*<div><code>([^<]*)</code>(?:, lines? <code>([^<]*)</code>)?[^\n]*</div>\s*<div>([\s\S]*?)</div>', chunk):
                n = sum(1 for x in review_bodies if x['pr'] == pr) + 1
                review_bodies.append(dict(id=f'RB{pr}-{n:03d}', pr=pr, kind='review-body', section='Outside diff (old layout)', review=rv['id'], at=(rv['at'] or '')[:10], sev='?',
                    title=re.sub(r'<[^>]*>', '', f.group(1)).strip(), path=f.group(2), line=f.group(3), body=re.sub(r'<[^>]*>', '', f.group(4)).strip()))
json.dump(items, open(os.path.join(out, 'review-items.json'), 'w', encoding='utf-8'), indent=1, ensure_ascii=False)
json.dump(review_bodies, open(os.path.join(out, 'review-bodies.json'), 'w', encoding='utf-8'), indent=1, ensure_ascii=False)
json.dump(heads, open(os.path.join(out, 'heads.json'), 'w'), indent=1)
print(collections.Counter((x['pr'], x['sev'], x['state']) for x in items))
print(len(items), 'thread items;', len(review_bodies), 'review-body findings:', collections.Counter((r['pr'], r['section'][:30], r['sev']) for r in review_bodies))
