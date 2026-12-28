// The install boxes: two tabs and a copy button. Without this file both ways to install show, one under the other.
document.documentElement.classList.add('js');
document.querySelectorAll('.install').forEach((box, n) => {
  const tabs = [...box.querySelectorAll('[role=tab]')], panels = [...box.querySelectorAll('.panel')];
  const show = (i, focus) => tabs.forEach((tab, k) => {
    tab.setAttribute('aria-selected', k === i);
    tab.tabIndex = k === i ? 0 : -1;
    panels[k].hidden = k !== i;
    if (focus && k === i) tab.focus();
  });
  tabs.forEach((tab, i) => {
    tab.id = `tab-${n}-${i}`;
    panels[i].id = `way-${n}-${i}`;
    tab.setAttribute('aria-controls', panels[i].id);
    panels[i].setAttribute('role', 'tabpanel');
    panels[i].setAttribute('aria-labelledby', tab.id);
    tab.onclick = () => show(i);
    tab.onkeydown = (e) => {
      if (e.key === 'ArrowRight' || e.key === 'ArrowLeft') { e.preventDefault(); show(1 - i, true); }
    };
  });
  if (tabs.length) show(0);
  box.querySelectorAll('.copy').forEach((button) => {
    button.onclick = async () => {
      const text = button.previousElementSibling;
      let done = true;
      try { await navigator.clipboard.writeText(text.textContent.trim()); } catch {
        // No clipboard here (an old browser, no permission): select it, so that ⌘C does it.
        getSelection().selectAllChildren(text);
        done = document.execCommand('copy');
      }
      button.textContent = done ? 'Copied' : 'Press ⌘C';
      setTimeout(() => { button.textContent = 'Copy'; }, 1800);
    };
  });
});

// The rows of agents: each row holds its agents eight times, wider than any screen twice over, so that it can run on without a gap.
document.querySelectorAll('.rows ul').forEach((row) => {
  const agents = [...row.children];
  for (let copy = 1; copy < 8; copy++) agents.forEach((li) => {
    const twin = li.cloneNode(true);
    twin.classList.add('copy2');
    twin.setAttribute('aria-hidden', 'true');
    row.append(twin);
  });
});

// The pointer, drawn as AnyCU draws a cursor: ink for the visitor, the brand's blue on what can be pressed, an agent's
// colour on that agent. A click leaves the ring an agent's click leaves.
const SHAPE = 'M636.9 608.8 L566.7 730.4 C549.2 760.6 510.6 771.0 480.5 753.5 C470.9 748.0 462.9 740.0 457.4 730.4 L336.9 521.9 C319.5 491.7 329.9 453.1 360.0 435.7 C374.3 427.5 391.1 425.1 407.1 429.1 L487.0 449.3 C503.4 453.5 520.6 453.5 537.0 449.3 L617.0 429.1 C650.7 420.6 685.1 441.1 693.6 474.9 C697.6 490.8 695.3 507.7 687.1 521.9 Z M563.1 313.1 C563.1 341.2 540.2 364.1 512.0 364.1 C483.8 364.1 461.0 341.2 461.0 313.1 C461.0 284.9 483.8 262.0 512.0 262.0 C540.2 262.0 563.1 284.9 563.1 313.1 Z';
const cursor = (colour) => `url("data:image/svg+xml,${encodeURIComponent(`<svg xmlns='http://www.w3.org/2000/svg' width='32' height='32' viewBox='0 0 32 32'><g transform='translate(5 4) rotate(150) scale(0.047) translate(-512 -775)'><path d='${SHAPE}' fill='${colour}' stroke='white' stroke-width='44' stroke-linejoin='round' paint-order='stroke'/></g></svg>`)}") 5 4`;
if (matchMedia('(hover:hover) and (pointer:fine)').matches) {
  const root = document.documentElement.style;
  root.setProperty('--cur', cursor('#0A0A0C'));
  root.setProperty('--cur-go', cursor('#3D5AFE'));
  document.querySelectorAll('.rows li').forEach((li) => li.style.setProperty('--cur', cursor(li.style.getPropertyValue('--c'))));
  addEventListener('pointerdown', (e) => {
    const ring = document.createElement('i');
    ring.className = 'click';
    ring.style.left = `${e.clientX}px`;
    ring.style.top = `${e.clientY}px`;
    const agent = e.target.closest?.('.rows li');
    if (agent) ring.style.setProperty('--c', agent.style.getPropertyValue('--c'));
    document.body.append(ring);
    ring.onanimationend = () => ring.remove();
  });
}
