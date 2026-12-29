const { test } = require('node:test');
const assert = require('node:assert/strict');
const vm = require('node:vm');
const fs = require('node:fs');
const path = require('node:path');
const html = fs.readFileSync(path.join(__dirname, 'src/index.html'), 'utf8');
const script = html.split('<script>')[1].split('</script>')[0];

function desk(previous) {
  const nodes = new Map();
  const storage = previous?.storage ?? new Map();
  const files = previous?.files ?? new Map([['a', 'first'], ['b', 'second']]);
  const parked = previous?.parked ?? new Map();
  const ui = id => {
    if (!nodes.has(id)) nodes.set(id, {
      focus() {}, scrollIntoView() {}, setSelectionRange(a,b) { this.selectionStart=a; this.selectionEnd=b; },
      dataset: {}, children: [], hidden: true,
      set value(text) { this.textValue = id === 'scene-text' ? text.replace(/\r\n?/g, '\n') : text; },
      get value() { return this.textValue; },
      set innerHTML(_) { this.children = []; },
      addEventListener(event, fn) { this[event] = fn; },
      append(node) { this.children.push(node); },
    });
    return nodes.get(id);
  };
  const seen = text => ({ hash: text, len: text.length, existed: true });
  const native = { fail: false, writes: 0, async invoke(name, args) {
    if (name === 'mark_place') native.place=args;
    if (name === 'resuming') return native.resume;
    if (name === 'books') return [{path:'book', title:'Novel', words:2, scenes:2}];
    if (name === 'shelf_now') {
      await native.beforeShelfInfo?.();
      return native.shelfInfo ?? { root:'/books', private:true };
    }
    if (name === 'folders') return native.folders(args.dir);
    if (name === 'choose_shelf') return native.chooseShelf(args);
    if (name === 'outline') {
      await native.beforeOutline?.();
      return {title:'Novel', words:2, scenes:[]};
    }
    if (name === 'read_scene') {
      assert.equal(args.book,'book','read belongs to the selected book');
      await native.beforeRead?.();
      const text = files.get(args.path);
      return {text, seen:seen(text), path:args.path, title:args.path};
    }
    if (name === 'save_scene') {
      assert.equal(args.book,'book','write belongs to the selected book');
      native.writes++;
      await native.beforeSave?.(args);
      if (native.fail) throw Error('disk full');
      const old = files.get(args.path);
      if (args.seen.hash !== old) {
        let number = native.writes;
        while (parked.has('parked-' + number)) number++;
        const kept = 'parked-' + number;
        parked.set(kept, args.text);
        await native.afterParking?.();
        return {result:'conflict', theirs:old, kept};
      }
      files.set(args.path,args.text);
      return {result:'ok', seen:seen(args.text), words:1};
    }
    if (name === 'drop_copy') {
      if (native.failedDrops?.has(args.path)) throw Error('trash unavailable');
      assert.ok(parked.delete(args.path));
    }
    return null;
  }};
  const context = {
    window:{ __TAURI__:{core:native} }, document:{
      getElementById:ui, createElement:()=>ui(Symbol()), querySelector:ui,
      querySelectorAll:()=>[ui('first')], addEventListener(event, fn){ this[event]=fn; }, visibilityState:'visible',
    },
    localStorage:{ getItem:k=>storage.get(k), setItem:(k,v)=>storage.set(k,v), removeItem:k=>storage.delete(k) },
    setTimeout:()=>1, clearTimeout(){}, console,
  };
  vm.runInNewContext(script.replace('  showShelf();\n})();', '  globalThis.api = {showEditor, save, showShelf};\n})();'),context);
  return {ui, files, native, storage, parked, resume:()=>context.document.visibilitychange(),
    open:id=>context.api.showEditor({path:id, book:'book'}), shelf:()=>context.api.showShelf(), save:()=>context.api.save(),
    type(text) {
      if (ui('scene-text').readOnly) return false;
      ui('scene-text').value=text; ui('scene-text').input();
      return true;
    }};
}

function gate() {
  let arrive, release;
  const entered = new Promise(resolve => { arrive = resolve; });
  const wait = new Promise(resolve => { release = resolve; });
  return { entered, release, stop() { arrive(); return wait; } };
}

for (const lateFailure of [false, true]) {
  test(`folder picking ignores a late ${lateFailure ? 'failure' : 'listing'} for an older place`, async () => {
    const d = desk(), old = gate();
    d.native.shelfInfo = {root:'/shelf', private:false, shared_storage:true, places:[
      {path:'/novels', name:'Novels'}, {path:'/poems', name:'Poems'},
    ]};
    d.native.folders = async dir => {
      if (dir === '/novels') {
        await old.stop();
        if (lateFailure) throw Error('permission denied');
      }
      return [{path:dir + '/drafts', name:'Drafts'}];
    };
    const chosen = gate();
    d.native.chooseShelf = async args => {
      assert.equal(args.dir, '/poems');
      await chosen.stop();
    };
    await d.ui('change-place').click();
    const [novels, poems] = d.ui('place-list').children.map(row => row.children[0]);
    const previous = novels.click();
    await old.entered;
    await poems.click();
    old.release();
    await previous;
    assert.equal(d.ui('crumb').textContent, '/poems');
    assert.equal(d.ui('use-folder').textContent, 'Keep my books in poems');
    assert.equal(d.ui('folder-list').children.length, 1);
    const move = d.ui('use-folder').click();
    await chosen.entered;
    chosen.release();
    await move;
  });
}

test('the previous folder cannot be confirmed while another folder is loading', async () => {
  const d = desk(), next = gate();
  d.native.shelfInfo = {root:'/shelf', books:1, private:false, shared_storage:true, places:[
    {path:'/novels', name:'Novels'}, {path:'/poems', name:'Poems'},
  ]};
  d.native.folders = async dir => { if (dir === '/poems') await next.stop(); return []; };
  await d.ui('change-place').click();
  const [novels, poems] = d.ui('place-list').children.map(row => row.children[0]);
  await novels.click();
  await d.ui('use-folder').click();
  assert.equal(d.ui('bring').hidden, false);
  const later = poems.click();
  await next.entered;
  assert.ok(d.ui('browse').hidden || d.ui('use-folder').disabled);
  assert.ok(d.ui('browse').hidden || d.ui('bring').hidden);
  next.release();
  await later;
  assert.equal(d.ui('bring').hidden, true);
  assert.equal(d.ui('use-folder').textContent, 'Keep my books in poems');
});

test('leaving the folder picker dismisses a pending storage check', async () => {
  const d = desk(), check = gate();
  d.native.shelfInfo = {root:'/shelf', private:false, shared_storage:false, places:[]};
  await d.shelf();
  await d.ui('change-place').click();
  d.native.beforeShelfInfo = () => check.stop();
  const late = d.ui('check-again').click();
  await check.entered;
  d.native.beforeShelfInfo = undefined;
  await d.ui('back').onclick();
  check.release();
  await late;
  assert.equal(d.ui('shelf-view').hidden, false);
  assert.equal(d.ui('where-view').hidden, true);
});

test('C02 switching scenes flushes the draft to its own scene',async()=>{
  const d=desk(); await d.open('a'); d.type('my edit'); await d.open('b'); await d.save();
  assert.equal(d.files.get('a'),'my edit');
  assert.equal(d.files.get('b'),'second');
});

test('M03 Keep mine requires a new choice after another desktop edit',async()=>{
  const d=desk(); await d.open('a'); d.files.set('a','desktop'); d.type('my edit'); await d.save();
  assert.equal(d.ui('conflict').hidden, false);
  assert.equal(d.ui('theirs-text').textContent, 'desktop');
  d.files.set('a','newer desktop'); await d.ui('keep-mine').click();
  assert.equal(d.files.get('a'),'newer desktop');
  assert.equal(d.ui('theirs-text').textContent,'newer desktop');
});

test('opening, refreshing or settling CRLF text leaves a clean editor', async () => {
  const d = desk();
  d.files.set('a', 'one\r\ntwo');
  await d.open('a');
  await d.save();
  assert.equal(d.native.writes, 0, 'opening');
  d.files.set('a', 'new\r\nline');
  await d.resume();
  await d.save();
  assert.equal(d.native.writes, 0, 'refreshing');
  d.files.set('a', 'other\r\nline');
  d.type('my draft');
  await d.save();
  await d.ui('keep-both').click();
  const writes = d.native.writes;
  await d.ui('back').onclick();
  assert.equal(d.native.writes, writes, 'settling');
  assert.equal(d.files.get('a'), 'other\r\nline');
});

test('reopening a draft counts the words actually shown', async () => {
  const d = desk();
  await d.open('a');
  d.type('one two three');
  // Leave a draft without letting the autosave timer fire.
  const recovery = desk();
  for (const [key, value] of d.storage) recovery.storage.set(key, value);
  await recovery.open('a');
  assert.equal(recovery.ui('bar-count').textContent, '3 w');
});

test('Back holds the editor until its destination is ready', async () => {
  const d = desk();
  await d.open('a');
  d.type('keep these words');
  const outline = gate();
  d.native.beforeOutline = outline.stop;
  const back = d.ui('back').onclick();
  await outline.entered;
  const typed = d.type('too late');
  outline.release();
  await back;
  assert.equal(typed, false);
  assert.equal(d.ui('editor-view').hidden, true);
  assert.equal(d.files.get('a'), 'keep these words');
});

test('a failed scene exit keeps editing and saving the same scene', async () => {
  for (const leave of [d => d.ui('back').onclick(), d => d.open('b')]) {
    const d = desk();
    await d.open('a');
    const fail = () => { throw Error('cannot load destination'); };
    d.native.beforeOutline = d.native.beforeRead = fail;
    await leave(d);
    assert.match(d.ui('saved-state').textContent, /cannot load destination/);
    assert.equal(d.type('still here'), true);
    assert.ok(d.storage.size);
    await d.save();
    assert.equal(d.files.get('a'), 'still here');
    assert.equal(d.files.get('b'), 'second');
  }
});

test('a pending conflict read cannot offer words that were never parked', async () => {
  const d = desk();
  await d.open('a');
  d.files.set('a', 'desktop');
  d.type('already parked');
  const read = gate();
  d.native.beforeRead = read.stop;
  const saving = d.save();
  await read.entered;
  const typed = d.type('words after parking');
  read.release();
  await saving;
  assert.equal(typed, false);
  await d.ui('keep-both').click();
  assert.deepEqual([...d.parked.values()], ['already parked']);
  assert.equal(d.storage.size, 0);
});

test('when the conflict read fails the draft can still be edited and retried', async () => {
  const d = desk();
  await d.open('a');
  d.files.set('a', 'desktop');
  d.type('first draft');
  d.native.beforeRead = () => { throw Error('read failed'); };
  assert.equal(await d.save(), false);
  assert.equal(d.type('second draft'), true);
  d.native.beforeRead = null;
  await d.save();
  assert.equal(d.ui('mine-text').textContent, 'second draft');
  await d.ui('keep-theirs').click();
  assert.deepEqual([...d.parked.values()], ['first draft']);
  assert.match(d.ui('saved-state').textContent, /1 phone copy remains.*parked-1/i);
});

test('undoing to the saved text settles autosave without a write', async () => {
  const d = desk();
  await d.open('a');
  d.type('first edited');
  d.type('first');
  await d.save();
  assert.equal(d.native.writes, 0);
  assert.equal(d.ui('saved-state').dataset.state, 'saved');
  assert.equal(d.storage.size, 0);
});

test('two clicks on an old conflict cannot approve a newer desktop revision', async () => {
  const d = desk();
  await d.open('a');
  d.files.set('a', 'desktop');
  d.type('phone draft');
  await d.save();
  d.files.set('a', 'newer desktop');
  const reading = gate();
  let reads = 0;
  d.native.beforeRead = () => { if (++reads === 1) return reading.stop(); };
  const first = d.ui('keep-mine').click();
  await reading.entered;
  const second = d.ui('keep-mine').click();
  reading.release();
  await Promise.all([first, second]);
  assert.equal(d.files.get('a'), 'newer desktop');
  assert.equal(d.ui('theirs-text').textContent, 'newer desktop');
  assert.equal(d.native.writes, 1);
});

test('Keep theirs accounts for copies parked while typing and reports failed trash', async () => {
  const d = desk();
  await d.open('a');
  d.files.set('a', 'desktop');
  d.type('first phone draft');
  d.native.beforeSave = () => {
    if (d.native.writes === 1) d.type('second phone draft');
  };
  await d.save();
  assert.equal(d.parked.size, 2);
  d.native.failedDrops = new Set(['parked-2']);
  await d.ui('keep-theirs').click();
  assert.deepEqual([...d.parked.values()], ['first phone draft', 'second phone draft']);
  assert.match(d.ui('saved-state').textContent, /2 phone copies remain.*parked-1.*parked-2/i);
  assert.equal(d.files.get('a'), 'desktop');
});

test('after reopening a draft the comparison reports earlier phone copies', async () => {
  const d = desk();
  await d.open('a');
  d.files.set('a', 'desktop');
  d.type('phone draft');
  await d.save();
  const reopened = desk(d);
  await reopened.open('a');
  await reopened.save();
  await reopened.ui('keep-theirs').click();
  assert.deepEqual([...d.parked.values()], ['phone draft']);
  assert.match(reopened.ui('saved-state').textContent, /1 phone copy remains.*parked-1/i);
});

test('reopening while the parking reply was pending warns about unconfirmed copies', async () => {
  const d = desk();
  await d.open('a');
  d.files.set('a', 'desktop');
  d.type('phone draft');
  const reply = gate();
  d.native.afterParking = reply.stop;
  const saving = d.save();
  await reply.entered;
  const reopened = desk(d);
  await reopened.open('a');
  await reopened.save();
  await reopened.ui('keep-theirs').click();
  const note = reopened.ui('saved-state').textContent;
  reply.release();
  await saving;
  assert.match(note, /another phone copy may remain/i);
});

test('M29 disk failure retains a retryable draft and displays the error',async()=>{
  const d=desk(); await d.open('a'); d.native.fail=true; d.type('my draft');
  await d.save().catch(()=>{});
  assert.match(d.ui('saved-state').textContent,/disk full/i);
  assert.ok([...d.storage.values()].some(text=>text.includes('my draft')));
  d.native.fail=false; await d.save(); assert.equal(d.files.get('a'),'my draft');
});


test('M28 tag-like scene titles remain literal text in the title bar',async()=>{
  const d=desk(); d.files.set('<old title>','draft'); await d.open('<old title>');
  assert.equal(d.ui('bar-title').textContent,'<old title>');
});
test('M37 New book stays available on an occupied shelf',()=>{
  const empty=html.split('<div id="empty-shelf"')[1].split('</div>')[0];
  assert.ok(!empty.includes('id="new-book-form"'));
  assert.ok(html.includes('id="new-book-form"'));
});

test('resume restores a clamped Unicode column and remembers reading without an edit',async()=>{
  const d=desk(); d.files.set('a','one\n😀two');
  d.native.resume={book:'book',path:'a',line:41,column:2,paragraph:42};
  await d.shelf(); await d.ui('resume').click();
  assert.equal(d.ui('scene-text').selectionStart,7);
  d.ui('scene-text').selectionStart=6; await d.ui('back').onclick();
  assert.equal(d.native.place.line,1); assert.equal(d.native.place.column,1);
});

test('the browser prototype opens each book and reads its own manuscript',async()=>{
  const context={window:{},localStorage:{getItem:()=>null,setItem(){}}};
  vm.runInNewContext(fs.readFileSync(path.join(__dirname,'src/demo.js'),'utf8'),context);
  const backend=context.window.grimoireDemo;
  const [first,second]=await backend.books();
  const outline=await backend.outline({book:second.path});
  assert.equal(outline.title,second.title);
  const row=outline.scenes[0];
  assert.equal((await backend.read_scene({book:second.path,path:row.path})).title,'The Ledger');
  assert.ok(!(await backend.outline({book:first.path})).scenes.some(s=>s.path===row.path));
  assert.ok(fs.readFileSync(path.join(__dirname,'prototype.html'),'utf8').includes('url=src/index.html'));
});

test('the prototype retains each distinct refused draft across a restart', async () => {
  const storage = new Map();
  const start = () => {
    const context = {window:{}, localStorage:{ getItem:k=>storage.get(k), setItem:(k,v)=>storage.set(k,v) }};
    vm.runInNewContext(fs.readFileSync(path.join(__dirname,'src/demo.js'),'utf8'), context);
    return context.window.grimoireDemo;
  };
  const backend = start();
  const book = (await backend.books())[0].path;
  const scene = (await backend.outline({book})).scenes[0].path;
  const { seen } = await backend.read_scene({book, path:scene});
  backend.simulate({book, path:scene});
  const texts = ['water by the steps', 'water halfway up the steps'];
  const paths = [];
  for (const text of texts) {
    const result = await backend.save_scene({book, path:scene, text, seen});
    assert.equal(result.result, 'conflict');
    paths.push(result.kept);
  }
  const reopened = start();
  assert.notEqual(paths[0], paths[1]);
  for (const [i, copy] of paths.entries()) {
    assert.equal((await reopened.read_scene({book,path:copy})).text, texts[i]);
  }
});
