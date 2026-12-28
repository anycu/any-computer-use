// The desk: a drawing of a Mac in which two agents work while the visitor types. Nothing typed here is sent or kept.
(() => {
  const desk = document.querySelector('.desk');
  if (!desk) return;
  const $ = (sel, from = desk) => from.querySelector(sel), $$ = (sel) => [...desk.querySelectorAll(sel)];
  const stage = $('.stage'), note = $('textarea'), ask = $('.ask'), preview = $('.preview'), shop = $('.shop');
  const count = document.querySelector('.count'), line = $('.line', count), again = $('.again', count), say = document.querySelector('.say-live');
  const calm = matchMedia('(prefers-reduced-motion: reduce)');
  const fmt = (n) => String(n).replace(/\B(?=(\d{3})+$)/g, ',');
  const plural = (n, one) => `${n} ${one}${n === 1 ? '' : 's'}`;

  // The stage has a fixed size of its own and is scaled to the page (on a phone it flows instead).
  const fit = () => {
    const wide = parseFloat(getComputedStyle(desk).getPropertyValue('--W'));
    desk.style.setProperty('--s', desk.clientWidth / wide);
    agents.forEach((a) => a.at && a.put(a.spot(a.at)));
  };

  // cubic-bezier(.35, 0, .2, 1), as the app's cursor travels
  const ease = (x) => {
    let lo = 0, hi = 1, t = x;
    const b = (p, q) => 3 * (1 - t) * (1 - t) * t * p + 3 * (1 - t) * t * t * q + t * t * t;
    for (let i = 0; i < 18; i++) { t = (lo + hi) / 2; if (b(.35, .2) < x) lo = t; else hi = t; }
    return b(0, 1);
  };

  /** An agent has a clock of its own. Paused or stopped the clock stands, and with it everything the agent does. */
  class Agent {
    constructor(name) {
      this.name = name;
      this.cursor = $(`.cursor.${name.toLowerCase()}`);
      this.tag = $('.tag', this.cursor);
      this.row = $(`.row[data-agent=${name}]`);
      this.reset();
    }
    reset() {
      Object.assign(this, {time: 0, done: 0, is: 'working', wait: null, move: null, at: null, held: null, waiting: false, ended: false});
      this.cursor.className = `cursor ${this.name.toLowerCase()}`;
      this.tag.textContent = this.name;
      this.step('Starting');
    }
    get runs() { return !this.held && !this.ended; }
    tick(ms) {
      if (!this.runs) return;
      this.time += ms;
      if (this.move) {
        const {from, at, t, len} = this.move, p = Math.min(1, (this.time - t) / len), k = ease(p), q = 1 - k, to = this.spot(at);
        // a gentle arc: the control point stands 12 % of the way off the straight line
        const cx = (from.x + to.x) / 2 + (to.y - from.y) * .12, cy = (from.y + to.y) / 2 - (to.x - from.x) * .12;
        this.put({x: q * q * from.x + 2 * q * k * cx + k * k * to.x, y: q * q * from.y + 2 * q * k * cy + k * k * to.y});
        if (p === 1) { this.at = at; this.move = null; }
      }
      if (this.wait && this.time >= this.wait.until) { const go = this.wait.go; this.wait = null; go(); }
    }
    sleep(ms) { return new Promise((go) => { this.wait = {until: this.time + ms, go}; }); }
    /** Where a target is on the stage, whatever the scale. */
    spot({el, x, y}) {
      const s = stage.getBoundingClientRect(), r = el.getBoundingClientRect(), k = s.width / stage.offsetWidth || 1;
      return {x: (r.left - s.left + r.width * x) / k, y: (r.top - s.top + r.height * y) / k};
    }
    put(p) { this.pos = p; this.cursor.style.transform = `translate(${p.x}px,${p.y}px)`; }
    appear(el, x, y) { this.at = {el, x, y}; this.put(this.spot(this.at)); this.cursor.classList.add('on'); }
    async go(el, x = .5, y = .5) {
      const at = {el, x, y}, to = this.spot(at), from = this.pos;
      if (calm.matches) { this.at = at; this.put(to); return this.sleep(260); }
      const len = Math.max(160, Math.min(400, 140 + Math.hypot(to.x - from.x, to.y - from.y) * .7));
      this.at = null;
      this.move = {from, at, t: this.time, len};
      await this.sleep(len + 60);
    }
    async press() {
      const ring = $('.ring', this.cursor);
      this.cursor.classList.add('down');
      ring.classList.remove('go'); void ring.offsetWidth; ring.classList.add('go');
      await this.sleep(110);
      this.cursor.classList.remove('down');
      await this.sleep(60);
    }
    did(n = 1) { this.done += n; counts(); }
    step(text) { this.said = text; this.show(); }
    show() {
      const {row, held} = this;
      row.dataset.is = held || (this.ended ? 'done' : this.waiting ? 'waiting' : 'working');
      $('.step', row).textContent = held === 'stopped' ? 'Stopped' : held ? 'Paused' : this.said;
      const hold = $('.hold', row);
      hold.setAttribute('aria-label', `${held ? 'Resume' : 'Pause'} ${this.name}`);
      $('path', hold).setAttribute('d', held ? 'M2 1.5v9q0 1 .9.5l7.6-4.5q.8-.5 0-1L2.9 1Q2 .5 2 1.5Z' : 'M2 1h3v10H2ZM7 1h3v10H7Z');
      hold.disabled = this.ended;
      $('.stop', row).disabled = this.ended || held === 'stopped';
      this.cursor.classList.toggle('held', !!held);
      this.cursor.classList.toggle('idle', this.ended || this.waiting);
    }
    hold(how) {
      if (this.ended) return;
      this.held = how;
      this.show();
      head();
    }
    end(text) { this.ended = true; this.step(text); head(); finish(); }
  }

  const agents = [new Agent('Claude'), new Agent('Codex')], [claude, codex] = agents;

  // ---- what the visitor does
  let keys = 0, before = 0, wrote = 0, state = 'ready';
  note.addEventListener('input', () => { if (state !== 'over') { keys++; counts(); } });
  const written = () => Math.max(0, note.value.length - before);

  function counts() {
    if (state === 'over') return;
    line.innerHTML = keys
      ? `You: <b>${plural(keys, 'key')}</b> · Claude: <b>${plural(claude.done, 'step')}</b> · Codex: <b>${plural(codex.done, 'file')}</b> · Times an agent moved your pointer: <b>0</b>`
      : 'Go on, write something. You won’t disturb them.';
  }
  function finish() {
    if (!agents.every((a) => a.ended) || state === 'over') return;
    state = 'over';
    wrote = written();
    line.innerHTML = wrote
      ? `<b>Done.</b> You wrote ${plural(wrote, 'character')} while they worked. Nobody waited.`
      : '<b>Done.</b> You wrote nothing this time. Nobody waited.';
    say.textContent = line.textContent;
    again.hidden = false;
  }

  // ---- the Preview
  const all = $('.all'), title = $('.title span');
  function head() {
    const left = agents.filter((a) => !a.ended), stopped = left.length > 0 && left.every((a) => a.held === 'stopped');
    const works = left.filter((a) => !a.held).length;
    preview.classList.toggle('stopped', stopped);
    title.textContent = stopped ? 'Stopped. Nothing moves until you say so.' : !left.length ? 'Done' : works ? `${plural(works, 'agent')} working` : 'Paused';
    all.innerHTML = stopped ? 'Let them go on' : 'Stop all <kbd>⌃⌥⌘.</kbd>';
    all.hidden = !left.length;
    ask.classList.toggle('away', !claude.waiting || claude.held === 'stopped');
  }
  const stopAll = () => {
    if (state !== 'on') return;
    agents.forEach((a) => a.hold('stopped'));
    say.textContent = 'Stopped. Nothing moves until you say so.';
  };
  all.onclick = () => {
    if (preview.classList.contains('stopped')) { agents.forEach((a) => a.hold(null)); say.textContent = 'They go on.'; } else stopAll();
  };
  agents.forEach((a) => {
    $('.hold', a.row).onclick = () => a.hold(a.held ? null : 'paused');
    $('.stop', a.row).onclick = () => { a.hold('stopped'); $('.hold', a.row).focus({preventScroll: true}); };
  });
  addEventListener('keydown', (e) => {
    if (e.ctrlKey && e.altKey && e.metaKey && e.code === 'Period') { e.preventDefault(); stopAll(); }
  });

  // ---- the card
  let answer = null;
  const decide = () => new Promise((go) => {
    claude.waiting = true;
    claude.step('Waits for your answer');
    head();
    say.textContent = `${$('strong', ask).textContent}. ${$('.why', ask).textContent} Don’t allow, or Allow. Claude waits.`;
    answer = (yes) => {
      if (!answer) return;
      answer = null;
      claude.waiting = false;
      // The card goes; the keyboard goes back to the note if it was on the card.
      if (ask.contains(document.activeElement)) note.focus({preventScroll: true});
      head();
      go(yes);
    };
  });
  $('.no', ask).onclick = () => answer?.(false);
  $('.yes', ask).onclick = () => answer?.(true);

  // ---- Claude: three cells, the slide, the shop
  const cells = $$('.budget [data-put]'), total = $('.total'), heading = $('.slide h3'), bar = $('.now'), barText = $('.now-text');
  const windows = [$('.budget'), $('.slides')];
  const see = (i) => windows.forEach((w, k) => w.classList.toggle('off', k !== i));
  async function type(a, el, text, start = '') {
    for (let i = 1; i <= text.length; i++) { el.textContent = start + text.slice(0, i); await a.sleep(70); }
  }
  async function claudeWorks() {
    const a = claude;
    a.appear(windows[0], .3, .9);
    let sum = 1200;
    a.step('Reads Budget');
    await a.sleep(1000);
    for (const cell of cells) {
      a.step(`Budget: ${cell.previousElementSibling.textContent}`);
      await a.go(cell, .02, .62);
      await a.press(); a.did();
      cell.classList.add('chosen');
      await a.sleep(280);
      await type(a, cell, fmt(+cell.dataset.put));
      await a.sleep(220);
      sum += +cell.dataset.put;
      total.textContent = fmt(sum);
      cell.classList.remove('chosen');
      a.did();
      await a.sleep(620);
    }
    a.step('Offsite slides: the title');
    see(1);
    await a.go(heading, .72, .7);
    await a.press(); a.did();
    heading.classList.add('chosen');
    await a.sleep(420);
    await type(a, heading, `: ${fmt(sum)}`, 'This year’s offsite');
    heading.classList.remove('chosen');
    a.did();
    await a.sleep(560);
    a.step('Offsite slides: the bar');
    await a.go(bar, .5, .6);
    await a.press(); a.did();
    bar.classList.add('chosen');
    await a.sleep(380);
    bar.style.setProperty('--h', '128px');
    barText.textContent = fmt(sum);
    await a.sleep(520);
    bar.classList.remove('chosen');
    a.did();
    await a.sleep(700);
    a.step('Opens shop.example.com');
    shop.classList.remove('closed');
    a.did();
    await a.sleep(500);
    await a.go($('.order p'), .5, .5);
    await a.sleep(900);
    await a.go($('.buy'), .22, .66);
    await a.sleep(260);
    const yes = await decide();
    if (yes) {
      a.step('Clicks Place your order');
      await a.sleep(260);
      $('.buy').classList.add('down');
      await a.press();
      $('.buy').classList.remove('down');
      await a.sleep(160);
      $('.buy').hidden = true;
      $('.placed').hidden = false;
      a.did();
      await a.sleep(500);
      a.end('Placed the order you allowed');
      say.textContent += ' Order placed, in this drawing.';
    } else {
      a.step('Told no');
      await a.sleep(200);
      await a.go($('.order'), .04, .71);  // away from the button, with room for the words
      a.tag.textContent = 'Told no. Nothing was ordered.';
      say.textContent = 'Told no. Nothing was ordered.';
      await a.sleep(400);
      a.end('Told no. Nothing was ordered.');
    }
  }

  // ---- Codex: nine files into three folders, with the menu
  const files = $$('.item[data-to]'), menu = $('.menu'), grid = $('.grid');
  async function codexWorks() {
    const a = codex;
    a.appear(grid, .55, .93);
    a.step('Reads Downloads');
    await a.sleep(1500);
    for (const file of files) {
      const to = file.dataset.to, name = $('span', file).textContent;
      a.step(`${name} to ${to}`);
      await a.go($('svg', file), .6, .6);
      await a.press();
      file.classList.add('picked');
      await a.sleep(300);
      menu.hidden = false;
      menu.style.left = `${Math.min(file.offsetLeft + 44, grid.offsetWidth - 140)}px`;
      menu.style.top = `${Math.min(file.offsetTop + 34, grid.offsetHeight - 112)}px`;
      await a.sleep(420);
      const row = $(`[data-folder=${to}]`, menu);
      await a.go(row, .6, .6);
      row.classList.add('on');
      await a.press();
      row.classList.remove('on');
      menu.hidden = true;
      file.classList.remove('picked');
      file.classList.add('gone');
      const folder = $(`.item[data-name=${to}]`), n = ++folder.dataset.n;
      $('small', folder).textContent = plural(n, 'item');
      folder.classList.add('took');
      a.did();
      await a.sleep(260);
      folder.classList.remove('took');
      await a.sleep(640);
    }
    await a.go(grid, .5, .8);
    a.end('Moved 9 files into 3 folders');
  }

  // ---- the run
  function reset() {
    cells.forEach((c) => { c.textContent = ''; c.classList.remove('chosen'); });
    total.textContent = '1,200';
    heading.textContent = 'This year’s offsite';
    bar.style.removeProperty('--h');
    barText.textContent = '';
    shop.classList.add('closed');
    $('.buy').hidden = false;
    $('.placed').hidden = true;
    files.forEach((f) => f.classList.remove('gone', 'picked'));
    $$('.item[data-name]').forEach((f) => { f.dataset.n = 0; $('small', f).textContent = 'Empty'; });
    menu.hidden = true;
    see(0);
    answer = null;
    agents.forEach((a) => a.reset());
    keys = 0; before = note.value.length;
    again.hidden = true;
    say.textContent = '';
  }
  function start() {
    state = 'on';
    counts(); head();
    claudeWorks();
    codexWorks();
  }
  again.onclick = () => { reset(); start(); if (!matchMedia('(pointer: coarse)').matches) note.focus({preventScroll: true}); };

  // It starts when most of the desk can be seen, and its time stands while none of it can.
  let seen = false, last = 0;
  new IntersectionObserver(([e]) => {
    seen = e.isIntersecting;
    if (state === 'ready' && (e.intersectionRatio >= .6 || e.intersectionRect.height >= innerHeight * .7)) start();
  }, {threshold: [0, .2, .3, .4, .5, .6, .7, .8]}).observe(desk);
  requestAnimationFrame(function frame(now) {
    const ms = Math.min(now - last, 60);
    last = now;
    if (seen && state !== 'ready') agents.forEach((a) => a.tick(ms));
    requestAnimationFrame(frame);
  });
  reset(); fit(); counts();
  new ResizeObserver(fit).observe(desk);
})();
