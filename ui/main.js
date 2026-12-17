// clipMan — interfaz del historial
'use strict';

const T = window.__TAURI__;
if (!T || !T.core || !T.event) {
  document.body.innerHTML = '<p style="padding:24px;color:#f66;font:13px system-ui">' +
    'No se pudo conectar con el núcleo de clipMan. Ejecuta la app con `npm run dev`.</p>';
  throw new Error('Tauri API no disponible');
}

const { invoke } = T.core;
const { listen } = T.event;

const searchEl = document.getElementById('search');
const listEl = document.getElementById('list');
const emptyEl = document.getElementById('empty');
const emptyTitle = document.getElementById('empty-title');
const emptySub = document.getElementById('empty-sub');
const hintEl = document.getElementById('hint');
const hintText = document.getElementById('hint-text');
const footerEl = document.getElementById('footer');

const isMac = /Mac/i.test(navigator.userAgent);

let items = [];
let visibleIds = [];
let selectedId = null;
let hintTimer = null;

/* ---------- Iconos ---------- */

const ICONS = {
  star: '<svg viewBox="0 0 24 24" fill="currentColor"><path d="M12 2.8l2.8 5.8 6.4.9-4.6 4.5 1.1 6.4-5.7-3-5.7 3 1.1-6.4L2.8 9.5l6.4-.9L12 2.8z"/></svg>',
  x: '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.6" stroke-linecap="round"><path d="M6.5 6.5l11 11M17.5 6.5l-11 11"/></svg>',
};

/* ---------- Utilidades ---------- */

function rel(ts) {
  const d = Math.max(0, Date.now() - ts);
  if (d < 45e3) return 'ahora';
  const m = Math.floor(d / 6e4);
  if (m < 60) return `hace ${m} min`;
  const h = Math.floor(m / 60);
  if (h < 24) return `hace ${h} h`;
  return new Date(ts).toLocaleDateString('es-ES', { day: 'numeric', month: 'short' });
}

function firstLine(t) {
  const i = t.indexOf('\n');
  const line = i === -1 ? t : t.slice(0, i);
  const clean = line.replace(/\s+/g, ' ').trim();
  return clean || '…';
}

function metaOf(it) {
  return rel(it.ts);
}

/* ---------- Render ---------- */

function rowEl(it) {
  const row = document.createElement('div');
  row.className = 'row';
  row.dataset.id = it.id;

  const content = document.createElement('div');
  content.className = 'content';
  const text = document.createElement('div');
  text.className = 'text';
  text.textContent = firstLine(it.text);
  const meta = document.createElement('div');
  meta.className = 'meta';
  meta.textContent = metaOf(it);
  content.append(text, meta);

  const actions = document.createElement('div');
  actions.className = 'actions';

  const pinBtn = document.createElement('button');
  pinBtn.title = it.pinned ? 'Quitar de fijados' : 'Fijar (se queda arriba)';
  pinBtn.innerHTML = ICONS.star;
  if (it.pinned) pinBtn.classList.add('active');
  pinBtn.addEventListener('click', (e) => {
    e.stopPropagation();
    invoke('pin_item', { id: it.id, pinned: !it.pinned });
  });

  const delBtn = document.createElement('button');
  delBtn.title = 'Eliminar';
  delBtn.innerHTML = ICONS.x;
  delBtn.addEventListener('click', (e) => {
    e.stopPropagation();
    invoke('delete_item', { id: it.id });
  });

  actions.append(pinBtn, delBtn);
  row.append(content, actions);

  row.addEventListener('click', () => invoke('select_item', { id: it.id }));
  // Clic derecho: menú contextual (fijar / eliminar).
  row.addEventListener('contextmenu', (e) => {
    e.preventDefault();
    openCtxMenu(e.clientX, e.clientY, it);
  });

  return row;
}

function render() {
  const q = searchEl.value.trim().toLowerCase();
  const filtered = q ? items.filter((i) => i.text.toLowerCase().includes(q)) : items;
  const pinned = filtered.filter((i) => i.pinned);
  const rest = filtered.filter((i) => !i.pinned);
  visibleIds = [...pinned, ...rest].map((i) => i.id);

  listEl.textContent = '';

  if (!visibleIds.length) {
    listEl.hidden = true;
    emptyEl.hidden = false;
    if (q) {
      emptyTitle.textContent = 'Sin resultados';
      emptySub.textContent = `Nada coincide con «${q}».`;
    } else {
      emptyTitle.textContent = 'Tu historial está vacío';
      emptySub.textContent = 'Copia texto en cualquier app y aparecerá aquí.';
    }
    return;
  }

  listEl.hidden = false;
  emptyEl.hidden = true;

  if (pinned.length) {
    const lab = document.createElement('div');
    lab.className = 'section-label';
    lab.textContent = 'Fijados';
    listEl.appendChild(lab);
  }
  for (const it of pinned) listEl.appendChild(rowEl(it));
  if (pinned.length && rest.length) {
    const sep = document.createElement('div');
    sep.className = 'section-sep';
    listEl.appendChild(sep);
  }
  for (const it of rest) listEl.appendChild(rowEl(it));

  if (selectedId == null || !visibleIds.includes(selectedId)) selectedId = visibleIds[0];
  for (const r of listEl.querySelectorAll('.row')) {
    r.classList.toggle('selected', Number(r.dataset.id) === selectedId);
  }
  const sel = listEl.querySelector('.row.selected');
  if (sel) sel.scrollIntoView({ block: 'nearest' });
}

function moveSelection(delta) {
  if (!visibleIds.length) return;
  const idx = visibleIds.indexOf(selectedId);
  const next = idx === -1 ? 0 : Math.min(visibleIds.length - 1, Math.max(0, idx + delta));
  selectedId = visibleIds[next];
  render();
}

/* ---------- Avisos ---------- */

function showHint(text) {
  hintText.textContent = text;
  hintEl.hidden = false;
  clearTimeout(hintTimer);
  hintTimer = setTimeout(() => { hintEl.hidden = true; }, 9000);
}

document.getElementById('hint-close').addEventListener('click', () => {
  hintEl.hidden = true;
  clearTimeout(hintTimer);
});

/* ---------- Menú contextual ---------- */

const ctxEl = document.getElementById('ctxmenu');

function closeCtxMenu() {
  ctxEl.hidden = true;
  ctxEl.textContent = '';
}

function ctxItem(label, danger, action) {
  const btn = document.createElement('button');
  btn.type = 'button';
  btn.className = danger ? 'ctx-item danger' : 'ctx-item';
  btn.textContent = label;
  btn.addEventListener('click', () => {
    closeCtxMenu();
    action();
  });
  return btn;
}

function openCtxMenu(x, y, it) {
  ctxEl.textContent = '';
  ctxEl.append(
    ctxItem(it.pinned ? 'Quitar de fijados' : 'Fijar', false, () => {
      invoke('pin_item', { id: it.id, pinned: !it.pinned });
    }),
    ctxItem('Eliminar', true, () => {
      invoke('delete_item', { id: it.id });
    }),
  );
  ctxEl.hidden = false;
  // Ajustar a los límites de la ventana emergente.
  const left = Math.max(6, Math.min(x, window.innerWidth - ctxEl.offsetWidth - 6));
  const top = Math.max(6, Math.min(y, window.innerHeight - ctxEl.offsetHeight - 6));
  ctxEl.style.left = `${left}px`;
  ctxEl.style.top = `${top}px`;
}

ctxEl.addEventListener('contextmenu', (e) => e.preventDefault());
// Sin menú nativo del WebView en el resto de la ventana.
window.addEventListener('contextmenu', (e) => e.preventDefault());
// Cerrar al hacer clic fuera o al desplazar la lista.
window.addEventListener('mousedown', (e) => {
  if (!ctxEl.hidden && !ctxEl.contains(e.target)) closeCtxMenu();
});
listEl.addEventListener('scroll', closeCtxMenu);

/* ---------- Atajos dentro de la ventana ---------- */

window.addEventListener('keydown', (e) => {
  // Con el menú abierto: Escape/Enter solo lo cierran; el resto de teclas
  // cierran el menú y siguen su curso (p. ej. escribir busca).
  if (!ctxEl.hidden) {
    closeCtxMenu();
    if (e.key === 'Escape' || e.key === 'Enter') {
      e.preventDefault();
      return;
    }
  }
  if (e.key === 'ArrowDown') {
    e.preventDefault();
    moveSelection(1);
  } else if (e.key === 'ArrowUp') {
    e.preventDefault();
    moveSelection(-1);
  } else if (e.key === 'Enter') {
    e.preventDefault();
    if (selectedId == null) return;
    // ⇧↵ copia sin pegar; ↵ usa la configuración (auto-pegar).
    invoke('select_item', e.shiftKey ? { id: selectedId, paste: false } : { id: selectedId });
  } else if (e.key === 'Escape') {
    e.preventDefault();
    invoke('hide_popup_cmd');
  } else if ((e.metaKey || e.ctrlKey) && e.key === 'Backspace') {
    e.preventDefault();
    if (selectedId != null) invoke('delete_item', { id: selectedId });
  } else if (e.key === 'Delete' && !searchEl.value && selectedId != null) {
    e.preventDefault();
    invoke('delete_item', { id: selectedId });
  } else if (e.key.length === 1 && !e.metaKey && !e.ctrlKey && !e.altKey &&
             document.activeElement !== searchEl) {
    searchEl.focus(); // escribir directamente busca
  }
});

searchEl.addEventListener('input', () => {
  closeCtxMenu();
  selectedId = null;
  render();
});

/* ---------- Pie con atajos según plataforma ---------- */

(function buildFooter() {
  const hints = isMac
    ? [['↑↓', 'navegar'], ['↵', 'pegar'], ['⇧↵', 'solo copiar'], ['⌘⌫', 'eliminar'], ['esc', 'cerrar']]
    : [['↑↓', 'navegar'], ['↵', 'pegar'], ['⇧↵', 'solo copiar'], ['Ctrl+Supr', 'eliminar'], ['Esc', 'cerrar']];
  for (const [key, label] of hints) {
    const span = document.createElement('span');
    const kbd = document.createElement('kbd');
    kbd.textContent = key;
    span.appendChild(kbd);
    span.appendChild(document.createTextNode(label));
    footerEl.appendChild(span);
  }
})();

/* ---------- Eventos del backend ---------- */

listen('clipman:history', (ev) => {
  items = Array.isArray(ev.payload) ? ev.payload : [];
  render();
});

listen('clipman:show', () => {
  closeCtxMenu();
  searchEl.value = '';
  selectedId = null;
  render();
  searchEl.focus();
});

listen('clipman:paste-failed', (ev) => {
  showHint(isMac
    ? 'Para pegar automáticamente, concede acceso de Accesibilidad a clipMan: Ajustes → Privacidad y seguridad → Accesibilidad.'
    : 'No se pudo simular el pegado. El texto ya está en el portapapeles; pega con Ctrl+V.');
  // La ventana se ocultó tras la selección: reabrirla para que el aviso se vea.
  if (ev.payload === true) invoke('show_popup_cmd').catch(() => {});
});

invoke('get_state')
  .then((s) => {
    items = Array.isArray(s?.items) ? s.items : [];
    render();
  })
  .catch((err) => console.error('get_state', err));
