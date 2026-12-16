"""Build the pruned rc36 Minor inventory from raw/. Usage: python -I build.py"""
import json, re, collections
it = json.load(open('raw/review-items.json', encoding='utf-8'))
rb = json.load(open('raw/review-bodies.json', encoding='utf-8'))
dev = set(open('raw/dev-files.txt', encoding='utf-8').read().split())
brain = set(open('raw/brain-files.txt', encoding='utf-8').read().split())
heads = json.load(open('raw/heads.json'))
def reply_class(x):
    txt = ' '.join(r['body'] for r in x.get('replies', []))
    if re.search(r'defer|tracked in #|rc37|after the sprint|out of scope', txt, re.I): return 'deferred'
    if re.search(r'\bfixed\b|addressed|resolved in|thank you for (?:the )?fix|confirmed', txt, re.I): return 'fixed-claimed'
    if x.get('state') == 'resolved-by-owner-account' and x.get('replies'): return 'answered'
    return ''
rows = []
for x in it + rb:
    r = dict(x); r.pop('replies', None)
    rc = reply_class(x) if x['kind'] == 'thread' else ''
    exists_dev, exists_brain = x['path'] in dev, x['path'] in brain
    if x['id'] in ('CR242-009', 'CR242-010'): status = 'done: landed with #247 (help topic 41, Foot removed)'
    elif x['pr'] == 249 and x['sev'] == 'Major': status = 'done: fixed before #249 merged (r104-r106, 3f57db2)'
    elif x['pr'] == 250 and x['sev'] in ('Major', 'Critical'): status = "done: #250 merge gate (Neon r112-r126, merged 2026-12-16)"
    elif x.get('url', '').endswith(('4943793356', '4946784880')): status = 'candidate (deferred on thread by the owner, 2026-12-16)'
    elif rc == 'fixed-claimed': status = 'done: reply says fixed'
    elif rc == 'answered': status = 'done: answered on thread (kept as is)'
    elif not exists_dev: status = 'check: file gone from development'
    elif rc == 'deferred': status = 'candidate (deferred on thread)'
    elif x.get('state') == 'outdated': status = 'candidate (outdated thread, may be fixed)'
    else: status = 'candidate'
    r['status'] = status
    rows.append(r)
issue_items = [
 ('I246-1','#246','src/app/outline.rs','Prepare Study before switching to it after a failed restore'),
 ('I246-2','#246','src/app/outline.rs','Keep a newer Ctrl-Alt-Tab focus choice when an open is queued'),
 ('I246-3','#246','src/display/desk.rs','Clear the save error when the EPUB retry succeeds'),
 ('I246-4','#246','src/app/read/epub.rs','Keep Quote into draft open across screen changes (fixed on rc36/desk-refactor step 3, Q6)'),
 ('I246-5','#246','src/display/desk.rs','Do not restore an EPUB that the writer already closed'),
 ('I246-6','#246','src/display/sway.rs','Divider stays movable when an untouched edge falls between share values (1366 px, [500,100,400])'),
 ('I246-7','#246 (from #248)','src/session_ui_tests.rs','Light-theme boot-theme test cannot fail; use a recording backend, keep a dark control'),
 ('I246-8','#246 (from #249)','src/pdf_reader/protocol.rs','PDF metadata accepts Unicode format characters (Cf, e.g. U+202E); strip or reject in protocol.rs and worker.rs'),
 ('I234-F03','#234','crates/grimoire-brain/src/bounded_store/epub.rs','Legacy EPUB repair (medium)'),
 ('I234-F10','#234','crates/grimoire-brain/src/bounded_store/epub.rs','Outside rename during filing (large)'),
 ('I234-F15','#234','crates/grimoire-core/src/epub/archive.rs','ZIP comment can hide the real end record (medium)'),
 ('I234-F16','#234','crates/grimoire-core/src/epub/chapter.rs','Numbered list continuations (medium)'),
 ('I234-F25','#234','crates/grimoire-core/src/epub/reading.rs','Figure descriptions in reading places (medium)'),
 ('I234-F33','#234','src/app/outline.rs','Side outline after a pair change (medium)'),
 ('I234-F48','#234','src/app/read/reader.rs','Repeated paths in Contents (medium)'),
 ('I234-S1','#234 (from #233)','crates/grimoire-core/src/epub/reading.rs','Search worst case with folded graphemes, ~1.2 s on crafted input (medium)'),
 ('I234-S2','#234 (from #233)','src/app/read/reader.rs','Lost navigation notice when a missing-fragment link and a failed save land on one tick (small)'),
]
issue_items = [i for i in issue_items if i[0] in ('I246-7', 'I246-8')]  # the rest duplicate CR214/CR233/CR242 thread rows
issue_items += [
 ('CR254-A01','#254 review (architecture)','src/wros_cli_bundle.rs','Restore publishes the library before the CLI verifies it: a cache failure or a second opener returns an error with a populated folder, and retry is refused as not empty'),
 ('CR254-A02','#254 review (architecture, Trivial)','crates/grimoire-brain/src/graph/bundle/export.rs','Bundle export can replace an empty folder another process creates after the checks: publish without replacement'),
]
for iid, src, path, title in issue_items:
    rows.append(dict(id=iid, pr=None, kind='issue', source=src, sev='Minor', path=path, line=None, title=title, status='candidate' if path in dev else 'check: file gone from development'))
carry = [
 ('I243','#243','src/console_lock.rs','Sleep: Grimoire resumes and reports unlocked before the real unlock (lock code, sensitive)'),
 ('I244','#244','crates/wros-wayland/src/client.rs','Wayland client: keyboard and pointer capability removal is not handled'),
 ('I186','#186','nixos/scripts/wros-update-engine.py','Retry firmware cleanup after an update proves it starts (updater, root, sensitive)'),
 ('I187','#187','nixos/scripts/wros-update-engine.py','Walk update bundles through open directories, so a swapped folder cannot redirect the root checker (root, sensitive)'),
 ('I188','#188','nixos/scripts/wros-update-engine.py','A failed update at restart hangs on the error instead of starting the running version (updater, sensitive)'),
 ('I191','#191','nixos/scripts/wros-update-engine.py','A failed install leaves its generation behind and blocks later boot menus (updater, sensitive)'),
 ('I185','#185','nixos/scripts/wros-update-engine.py','Read firmware sticks without kernel filesystem mounts (root, sensitive, large; the firmware helper may live elsewhere)'),
 ('I192','#192','crates/wros-wayland/src/client.rs','The pointer is slow for the first seconds after start-up (recheck under sway first; may already be gone)'),
]
for iid, src, path, title in carry:
    rows.append(dict(id=iid, pr=None, kind='issue', source=src, sev='Bug', area='Carry-over bugs', path=path, line=None, title=title, status='candidate'))
json.dump(rows, open('inventory.json', 'w', encoding='utf-8'), indent=1, ensure_ascii=False)
cand = [r for r in rows if r['status'].startswith(('candidate', 'check'))]
def area(p):
    for k, v in [('assets/help', 'help and docs'), ('docs/', 'help and docs'), ('CHANGELOG', 'help and docs'), ('src/pdf_reader', 'PDF'), ('src/app/read/pdf', 'PDF'), ('pdf_reference', 'PDF'),
                 ('epub', 'EPUB'), ('src/app/read', 'Read and Library'), ('library', 'Read and Library'), ('catalogue', 'Read and Library'), ('filing', 'Read and Library'), ('import', 'Read and Library'),
                 ('grimoire-brain', 'Brain'), ('src/app/outline', 'Outline and Brain UI'), ('wros-wayland', 'Wayland and desk'), ('src/display', 'Wayland and desk'), ('sway', 'Wayland and desk'),
                 ('nixos/', 'NixOS and scripts'), ('os/', 'NixOS and scripts'), ('tools/', 'NixOS and scripts'), ('.github', 'CI')]:
        if k in p: return v
    return 'other app code'
groups = collections.defaultdict(list)
for r in cand: groups[r.get('area') or area(r['path'])].append(r)
L = ['# rc36 Minor-bug inventory', '',
     f"Built 2026-12-16. development at {open('raw/dev-head.txt').read().strip()}, #250 head {heads.get('250', ['?'])[0]}. Re-run `collect.py` and `build.py` to refresh.", '',
     'Duplicates removed: the deferred lists on #246 and #234 are the same findings as threads CR214-001/006-011, CR233-002/003 and CR242-011..016.', '',
     'Sources: every CodeRabbit thread on the 23 PRs merged into development since rc35, plus #250, that CodeRabbit did not resolve itself; findings outside the diff in review bodies; the deferred lists on #246 and #234. Full text of each finding is in `inventory.json` and `raw/`.', '',
     '## Status counts', '', '| Status | Count |', '|---|---|'] + [f'| {k} | {v} |' for k, v in collections.Counter(r['status'] for r in rows).most_common()] + ['',
     f'**Candidates for the rc36 pass: {len(cand)}**, grouped by area below. "outdated" means the code moved after the comment and the finding may already be gone. #250 rows are rechecked once it merges.', '']
for g in sorted(groups, key=lambda k: -len(groups[k])):
    L += [f'## {g} ({len(groups[g])})', '']
    for r in sorted(groups[g], key=lambda r: (r['path'], str(r['line']))):
        src = f"#{r['pr']}" if r['pr'] else r['source']
        L.append(f"- {r['id']} [{r['sev']}, {src}] `{r['path']}{':' + str(r['line']) if r['line'] else ''}` {r['title'] or '(untitled)'}{'' if r['status'] == 'candidate' else ' *(' + r['status'].split('(',1)[-1].rstrip(')') + ')*'}")
    L.append('')
L += ["Already fixed and waiting for the owner's laptop check (not in this pass): #183, #184, #193, #194, #195, #197, #198, #199, #200, #201, #202, #204.", '']
open('inventory.md', 'w', encoding='utf-8', newline='\n').write('\n'.join(L))
print(collections.Counter(r['status'] for r in rows)); print({g: len(v) for g, v in groups.items()})
