// Small progressive enhancements; every page reads fine without them.
{
  const ua = navigator.userAgent, phone = /iPhone|iPad|Android|Mobile/.test(ua);
  const os = /Windows/.test(ua) ? 'win' : /Mac|iPhone|iPad/.test(ua) ? 'mac' : /Linux|X11/.test(ua) && !/Android/.test(ua) ? 'linux' : 'mac';
  const mac = os === 'mac' && !/Android/.test(ua);
  if (!mac) for (const k of document.querySelectorAll('[data-mod]')) k.textContent = 'Ctrl';

  // Dark by default; the choice is remembered (applied early by an inline script)
  const root = document.documentElement, themeBtn = document.getElementById('theme');
  const label = () => {
    const light = root.dataset.theme === 'light', t = `Switch to ${light ? 'dark' : 'light'} mode`;
    themeBtn.setAttribute('aria-label', t); themeBtn.title = t;
    document.querySelector('meta[name=theme-color]').content = light ? '#ffffff' : '#0b0c0e';
  };
  themeBtn.onclick = () => {
    const light = root.dataset.theme !== 'light';
    if (light) root.dataset.theme = 'light'; else delete root.dataset.theme;
    try { localStorage.theme = light ? 'light' : 'dark'; } catch {}
    label();
  };
  label();

  // Copy buttons
  for (const box of document.querySelectorAll('.code')) {
    const b = document.createElement('button');
    b.className = 'copy'; b.type = 'button'; b.textContent = 'Copy';
    b.onclick = async () => {
      try { await navigator.clipboard.writeText(box.querySelector('code').textContent.trim()); b.textContent = 'Copied'; }
      catch { b.textContent = 'Press ' + (mac ? '⌘C' : 'Ctrl+C'); getSelection().selectAllChildren(box.querySelector('code')); }
      setTimeout(() => (b.textContent = 'Copy'), 1800);
    };
    box.append(b);
  }

  // Install tabs; opens on the visitor's system
  const tabs = [...document.querySelectorAll('[role=tab]')];
  const pick = (t, focus) => {
    for (const x of tabs) {
      const on = x === t;
      x.setAttribute('aria-selected', on); x.tabIndex = on ? 0 : -1;
      document.getElementById(x.getAttribute('aria-controls')).hidden = !on;
    }
    if (focus) t.focus();
  };
  tabs.forEach((t, i) => {
    t.onclick = () => pick(t);
    t.onkeydown = e => {
      const d = { ArrowRight: 1, ArrowLeft: -1 }[e.key];
      if (d) { e.preventDefault(); pick(tabs[(i + d + tabs.length) % tabs.length], true); }
    };
  });
  if (tabs.length) pick(document.getElementById('t-' + os));
  const get = document.getElementById('get');
  if (get && !phone) get.textContent = { mac: 'Install on macOS', linux: 'Install on Linux', win: 'Install on Windows' }[os];

  // Docs: mark the section being read
  const links = [...document.querySelectorAll('.toc a')];
  if (links.length) {
    const heads = links.map(a => document.querySelector(a.hash));
    const mark = () => {
      let i = heads.findLastIndex(h => h.getBoundingClientRect().top < 140);
      if (innerHeight + scrollY >= document.body.scrollHeight - 4) i = heads.length - 1;
      links.forEach((a, j) => (j === Math.max(i, 0) ? a.setAttribute('aria-current', 'true') : a.removeAttribute('aria-current')));
    };
    addEventListener('scroll', mark, { passive: true }); mark();
  }

  // The yard: dev → staging → main, promoted one step at a time
  const yard = document.getElementById('yard');
  if (yard) {
    const NAMES = ['main', 'staging', 'dev'], Y = [30, 104, 178];
    const start = () => ({
      // slot = position along the line; from = [track, slot] of the merged tip
      nodes: [{ t: 2, s: 0 }, { t: 2, s: 1 }, { t: 1, s: 2, from: [2, 1] }, { t: 0, s: 3, from: [1, 2] }, { t: 2, s: 3 }, { t: 2, s: 4 }, { t: 2, s: 5 }],
      ahead: [0, 0, 3], next: 6, fresh: null,
    });
    let st = start();
    yard.innerHTML = `<svg role="img" aria-labelledby="yard-t"><title id="yard-t"></title></svg>
      <div class="yard-ui"><div class="btns"><button class="btn" id="y-staging" type="button">Merge dev into staging</button><button class="btn" id="y-main" type="button">Merge staging into main</button><button class="btn" id="y-commit" type="button">Commit to dev</button></div>
      <pre class="log" id="y-log" aria-live="polite"></pre></div>`;
    const svg = yard.querySelector('svg'), log = yard.querySelector('#y-log');
    const [bS, bM, bC] = ['y-staging', 'y-main', 'y-commit'].map(i => document.getElementById(i));
    const plural = n => `${n} commit${n === 1 ? '' : 's'}`;
    const status = t => t === 0 ? 'production' : st.ahead[t] ? `${plural(st.ahead[t])} ahead of ${NAMES[t - 1]}` : `level with ${NAMES[t - 1]}`;

    const draw = () => {
      const small = innerWidth <= 680, W = small ? 620 : 1160, H = 212;
      const left = small ? 300 : 260, gap = small ? 62 : 92, x0 = left + 46;
      const last = Math.max(...st.nodes.map(n => n.s));
      const shift = Math.max(0, x0 + last * gap - (W - 48));
      const X = s => x0 + s * gap - shift;
      svg.setAttribute('viewBox', `0 0 ${W} ${H}`);
      let dim = '', lit = '', links = '', nodes = '', text = '';
      NAMES.forEach((n, t) => {
        const tip = Math.max(...st.nodes.filter(k => k.t === t).map(k => k.s));
        dim += `<path class="rail rest" d="M${left - 40} ${Y[t]}H${W + 1400}"/>`;
        lit += `<path class="rail lit t${t}" d="M${left - 40} ${Y[t]}H${X(tip)}"/>`;
        text += `<text x="0" y="${Y[t] + (small ? 2 : 0)}">${n}</text><text class="sub" x="0" y="${Y[t] + (small ? 28 : 21)}">${status(t)}</text>`;
      });
      for (const n of st.nodes) {
        const fresh = st.fresh === n, x = X(n.s);
        if (n.from) {
          const xa = X(n.from[1]), ya = Y[n.from[0]], yb = Y[n.t], r = 40;
          links += `<path class="rail link t${n.from[0]}${fresh ? '' : ' on'}" pathLength="1" d="M${xa} ${ya}H${Math.max(xa, x - r - 34)}C${x - 34} ${ya} ${x - 58} ${yb} ${x} ${yb}"/>`;
        }
        nodes += `<circle class="node${n.from ? ' merge' : ''} t${n.t} pop${fresh ? '' : ' on'}" cx="${x}" cy="${Y[n.t]}" r="${small ? 9 : 6}"/>`;
      }
      svg.innerHTML = `<title id="yard-t">${NAMES.map((n, t) => `${n}: ${status(t)}`).join('. ')}</title>
        <clipPath id="yc"><rect x="${left - 14}" y="0" width="${W + 1400}" height="${H}"/></clipPath><g clip-path="url(#yc)">${dim}${lit}${links}${nodes}</g>${text}`;
      if (st.fresh) requestAnimationFrame(() => requestAnimationFrame(() => { for (const e of svg.querySelectorAll('.link,.pop')) e.classList.add('on'); }));
      st.fresh = null;
      bS.disabled = !st.ahead[2]; bM.disabled = !st.ahead[1];
    };
    const add = n => { st.nodes.push(n); if (st.nodes.length > 40) st.nodes.shift(); st.next = n.s + 1; st.fresh = n; };
    const merge = t => {
      const src = Math.max(...st.nodes.filter(k => k.t === t).map(k => k.s)), n = st.ahead[t], a = NAMES[t], b = NAMES[t - 1];
      add({ t: t - 1, s: st.next, from: [t, src] });
      if (t - 1 > 0) st.ahead[t - 1] += n;
      st.ahead[t] = 0;
      draw();
      log.innerHTML = `<i># ${plural(n)} from ${a} to ${b}</i>\ngit checkout ${b}\ngit pull origin ${b}\ngit merge --no-ff origin/${a}\ngit push origin ${b}\ngit checkout dev`;
    };
    bS.onclick = () => merge(2);
    bM.onclick = () => merge(1);
    bC.onclick = () => { add({ t: 2, s: st.next }); st.ahead[2]++; draw(); log.innerHTML = `<i># new work on dev</i>\ngit commit\ngit push origin dev`; };
    log.innerHTML = `<i># dev is ${plural(3)} ahead of staging.\n# Merge it to see what runs.</i>`;
    draw();
    let w = innerWidth <= 680;
    addEventListener('resize', () => { const s = innerWidth <= 680; if (s !== w) { w = s; draw(); } });
  }
}
