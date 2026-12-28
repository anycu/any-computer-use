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
