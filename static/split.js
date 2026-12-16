// Split a bill: upload it, read it into lines, share each line between you
// and the people you name, save. Every number comes from the server
// (/api/v1/transactions/{id}/split*), so the website and the Android app
// always agree to the cent.
(function () {
  'use strict';
  var root = document.getElementById('split');
  if (!root) return;
  var API = '/api/v1/transactions/' + root.getAttribute('data-id');
  var TXN = '/transactions/' + root.getAttribute('data-id');

  var st = {
    data: null,      // last full answer from the server
    sheet: null,     // what you are editing
    computed: null,  // shares for `sheet` (refreshed after every edit)
    notes: [],
    status: '',
    statusBad: false,
    busy: false,
    typed: '',
    suggestions: [],
    suggestSeq: 0,
    seq: 0,
    timer: null
  };

  var KINDS = { tax: 'Tax', tip: 'Tip', fee: 'Fee', discount: 'Discount' };

  // ------------------------------------------------------------ helpers

  function h(tag, attrs, kids) {
    var el = document.createElement(tag);
    if (attrs) {
      Object.keys(attrs).forEach(function (k) {
        var v = attrs[k];
        if (v === null || v === undefined || v === false) return;
        if (k === 'class') el.className = v;
        else if (k === 'text') el.textContent = v;
        else if (k.slice(0, 2) === 'on') el.addEventListener(k.slice(2), v);
        else el.setAttribute(k, v === true ? '' : v);
      });
    }
    (kids || []).forEach(function (c) {
      if (c === null || c === undefined || c === false) return;
      el.appendChild(typeof c === 'string' ? document.createTextNode(c) : c);
    });
    return el;
  }

  function fmt(cents) {
    var neg = cents < 0, a = Math.abs(cents);
    var d = Math.floor(a / 100).toString().replace(/\B(?=(\d{3})+(?!\d))/g, ',');
    return (neg ? '-' : '') + '$' + d + '.' + ('0' + (a % 100)).slice(-2);
  }

  function plain(cents) {
    var a = Math.abs(cents);
    return Math.floor(a / 100) + '.' + ('0' + (a % 100)).slice(-2);
  }

  // "12.5", "$1,204.50", "-3" -> cents, or null.
  function parseMoney(s) {
    s = String(s).replace(/[\s,$]/g, '');
    if (!/^-?(\d+(\.\d{0,2})?|\.\d{1,2})$/.test(s)) return null;
    var neg = s[0] === '-';
    if (neg) s = s.slice(1);
    var parts = s.split('.');
    var cents = parseInt(parts[0] || '0', 10) * 100 + parseInt(((parts[1] || '') + '00').slice(0, 2), 10);
    return neg ? -cents : cents;
  }

  function weightLabel(w) {
    if (!w) return '';
    return (Math.round(w * 100) / 100) + '×';
  }

  function api(method, path, body, contentType) {
    var opts = { method: method, credentials: 'same-origin', headers: { accept: 'application/json' } };
    if (body !== undefined) {
      if (contentType) {
        opts.headers['content-type'] = contentType;
        opts.body = body;
      } else {
        opts.headers['content-type'] = 'application/json';
        opts.body = JSON.stringify(body);
      }
    }
    return fetch(API + path, opts).then(function (r) {
      return r.text().then(function (t) {
        var j = null;
        try { j = t ? JSON.parse(t) : {}; } catch (e) {}
        if (r.status === 401) { window.location.href = '/login?next=' + encodeURIComponent(location.pathname); throw new Error('Signed out.'); }
        if (!r.ok) throw new Error((j && j.error) || t || ('HTTP ' + r.status));
        return j;
      });
    });
  }

  function status(msg, bad) {
    st.status = msg || '';
    st.statusBad = !!bad;
    var el = document.getElementById('split-status');
    if (el) {
      el.textContent = st.status;
      el.className = 'split-status' + (st.statusBad ? ' error' : '');
    }
  }

  function people() { return st.sheet.people; }
  function lines() { return st.sheet.lines; }

  // ------------------------------------------------------------ server

  function take(d) {
    st.data = d;
    st.sheet = d.sheet;
    st.computed = d.computed;
    st.notes = d.notes || [];
    render();
  }

  function load() {
    return api('GET', '/split').then(take).catch(function (e) {
      root.textContent = '';
      root.appendChild(h('div', { class: 'card' }, [h('p', { class: 'error', text: e.message })]));
    });
  }

  // Keep the draft and refresh the shares, a moment after the last edit.
  function changed(now) {
    clearTimeout(st.timer);
    st.timer = setTimeout(sendDraft, now ? 0 : 450);
  }

  function sendDraft() {
    var mine = ++st.seq;
    return api('POST', '/split/draft', { sheet: st.sheet }).then(function (r) {
      if (mine !== st.seq) return;
      st.computed = r.computed;
      st.data.matches_charge = r.matches_charge;
      if (st.data.saved) st.data.saved.unsaved_changes = true;
      numbers();
    }).catch(function (e) {
      if (mine === st.seq) status(e.message, true);
    });
  }

  // Phones take 12-megapixel photos; a 2400px JPEG reads just as well and
  // uploads in a second. Also applies the photo's rotation.
  function shrink(file) {
    if (!/^image\//.test(file.type) || !window.createImageBitmap) return Promise.resolve(file);
    return createImageBitmap(file, { imageOrientation: 'from-image' }).then(function (bmp) {
      var scale = Math.min(1, 2400 / Math.max(bmp.width, bmp.height));
      var c = document.createElement('canvas');
      c.width = Math.round(bmp.width * scale);
      c.height = Math.round(bmp.height * scale);
      c.getContext('2d').drawImage(bmp, 0, 0, c.width, c.height);
      return new Promise(function (res) {
        c.toBlob(function (b) { res(b || file); }, 'image/jpeg', 0.88);
      });
    }).catch(function () { return file; });
  }

  function upload(file) {
    if (!file) return;
    if (lines().length && !window.confirm('Replace the ' + lines().length + ' lines you have with what this bill says?')) return;
    st.busy = true;
    render();
    status(st.data.parser === 'claude' ? 'Reading the bill…' : 'Reading the bill on your Pi… this can take half a minute.');
    shrink(file).then(function (blob) {
      return api('POST', '/receipt', blob, blob.type || file.type || 'application/octet-stream');
    }).then(function (d) {
      st.busy = false;
      take(d);
      status(d.sheet.lines.length ? 'Read ' + d.sheet.lines.length + ' lines. Check them against the bill, then pick who had what.' : '');
    }).catch(function (e) {
      st.busy = false;
      render();
      status(e.message, true);
    });
  }

  function save() {
    clearTimeout(st.timer);
    st.busy = true;
    render();
    status('Saving…');
    api('POST', '/split', { sheet: st.sheet }).then(function () {
      window.location.href = TXN;
    }).catch(function (e) {
      st.busy = false;
      render();
      status(e.message, true);
    });
  }

  function removeSplit() {
    var msg = 'Remove this split? The full charge will count toward your budget again. (Anything you entered in Splitwise stays there.)';
    if (!window.confirm(msg)) return;
    st.busy = true;
    render();
    api('DELETE', '/split').then(function () {
      window.location.href = TXN;
    }).catch(function (e) {
      st.busy = false;
      render();
      status(e.message, true);
    });
  }

  // ------------------------------------------------------------ edits

  function key(name) { return String(name).trim().replace(/\s+/g, ' ').toLowerCase(); }

  function onSheet(name) {
    return people().some(function (p) { return p.id !== 'me' && key(p.name) === key(name); });
  }

  // Anyone can be added by name; ids only need to be unique on this sheet.
  function addPerson(name) {
    name = String(name || '').trim().replace(/\s+/g, ' ');
    if (!name || onSheet(name)) return;
    if (key(name) === 'me' || key(name) === 'you') { status('You are already on the bill.', true); return; }
    people().push({ id: 'p' + Date.now().toString(36) + Math.random().toString(36).slice(2, 6), name: name });
    st.typed = '';
    render();
    changed(true);
    var input = document.getElementById('person-input');
    if (input) input.focus();
  }

  // Names you've split with before, as you type (most used first).
  function suggest(q) {
    var mine = ++st.suggestSeq;
    fetch('/api/v1/people?limit=8&q=' + encodeURIComponent(q), { credentials: 'same-origin' })
      .then(function (r) { return r.ok ? r.json() : { people: [] }; })
      .then(function (r) {
        if (mine !== st.suggestSeq) return;
        st.suggestions = r.people.filter(function (p) { return !onSheet(p.name); });
        drawSuggestions();
      }).catch(function () {});
  }

  function forget(p) {
    fetch('/api/v1/people/' + p.id, { method: 'DELETE', credentials: 'same-origin' }).then(function () { suggest(st.typed); });
  }

  // Chrome on Android can open the phone's contacts; other browsers can't.
  function fromContacts() {
    navigator.contacts.select(['name'], { multiple: true }).then(function (list) {
      (list || []).forEach(function (c) {
        var n = c.name && c.name[0];
        if (n && !onSheet(n)) people().push({ id: 'p' + Date.now().toString(36) + Math.random().toString(36).slice(2, 6), name: n });
      });
      render();
      changed(true);
    }).catch(function () {});
  }

  function removePerson(pid) {
    st.sheet.people = people().filter(function (p) { return p.id !== pid; });
    lines().forEach(function (l) { if (l.shares) delete l.shares[pid]; });
    render();
    changed(true);
  }

  function addLine(kind) {
    var l = { kind: kind, name: kind === 'item' ? '' : KINDS[kind], cents: 0, shares: {} };
    if (kind === 'item') {
      lines().splice(lastItemIndex() + 1, 0, l);
    } else {
      lines().push(l);
    }
    render();
    var inputs = root.querySelectorAll('[data-name="' + lines().indexOf(l) + '"]');
    if (inputs.length) inputs[0].focus();
    changed(true);
  }

  function lastItemIndex() {
    var last = -1;
    lines().forEach(function (l, i) { if (l.kind === 'item') last = i; });
    return last;
  }

  function removeLine(i) {
    lines().splice(i, 1);
    render();
    changed(true);
  }

  function setWeight(i, pid, w) {
    var l = lines()[i];
    l.shares = l.shares || {};
    if (w > 0) l.shares[pid] = w; else delete l.shares[pid];
    render();
    changed(true);
  }

  function cycle(i, pid) {
    var w = (lines()[i].shares || {})[pid] || 0;
    var next = w === 0 ? 1 : w === 1 ? 2 : w === 2 ? 3 : 0;
    setWeight(i, pid, next);
  }

  function askWeight(i, pid, name) {
    var l = lines()[i];
    var cur = (l.shares || {})[pid] || 0;
    var v = window.prompt('How many shares of “' + (l.name || 'this item') + '” for ' + name + '?\n1 = one share, 2 = twice as much, 0.5 = half, 0 = none.', String(cur));
    if (v === null) return;
    var w = parseFloat(String(v).replace(',', '.').replace(/[x×]/gi, ''));
    if (!isFinite(w) || w < 0) { status('Shares must be a number like 1, 2 or 0.5.', true); return; }
    setWeight(i, pid, w);
  }

  function everyone(i) {
    var l = lines()[i];
    l.shares = l.shares || {};
    var all = people().every(function (p) { return l.shares[p.id] > 0; });
    people().forEach(function (p) { if (all) delete l.shares[p.id]; else l.shares[p.id] = 1; });
    render();
    changed(true);
  }

  function evenly() {
    lines().forEach(function (l) {
      if (l.kind !== 'item') return;
      l.shares = {};
      people().forEach(function (p) { l.shares[p.id] = 1; });
    });
    render();
    changed(true);
  }

  function addDifferenceAsTip(diff) {
    lines().push({ kind: 'tip', name: 'Tip', cents: diff, shares: {} });
    render();
    changed(true);
  }

  // ------------------------------------------------------------ drawing

  function render() {
    var d = st.data, t = d.transaction;
    var sub = document.getElementById('split-sub');
    if (sub) sub.textContent = (t.merchant || t.name) + ' · ' + fmt(t.amount_cents);
    root.textContent = '';

    root.appendChild(billCard(d));
    st.notes.forEach(function (n) { root.appendChild(h('div', { class: 'note' }, [n])); });
    root.appendChild(peopleCard());
    root.appendChild(gridCard());
    root.appendChild(h('div', { id: 'split-foot' }));
    numbers();
  }

  function billCard(d) {
    var t = d.transaction;
    var file = h('input', {
      type: 'file', accept: 'image/*,application/pdf', class: 'visually-hidden', id: 'bill-file',
      onchange: function (e) { upload(e.target.files[0]); e.target.value = ''; }
    });
    var pick = function () { file.click(); };
    var kids = [
      h('div', { class: 'detail-amt' }, [fmt(t.amount_cents)]),
      h('h1', {}, [t.merchant || t.name]),
      h('p', { class: 'muted' }, [(t.date_label || t.date) + (t.pending ? ' · Pending' : '')]),
      file
    ];
    if (d.receipt) {
      kids.push(h('div', { class: 'bill-row' }, [
        h('a', { class: 'button', href: API + '/receipt', target: '_blank', rel: 'noopener' }, ['View bill']),
        h('button', { type: 'button', onclick: pick, disabled: st.busy }, ['Replace bill'])
      ]));
    } else {
      kids.push(h('div', { class: 'stack' }, [
        h('button', { type: 'button', class: 'primary wide', onclick: pick, disabled: st.busy }, ['Upload bill']),
      ]));
      kids.push(h('p', { class: 'muted small' }, [
        d.parser === 'claude' ? 'A photo or PDF. Claude reads it into lines you can fix.' : 'A photo or PDF. Your Pi reads it into lines you can fix.',
        ' Or type the items in below.'
      ]));
    }
    kids.push(h('p', { id: 'split-status', class: 'split-status' + (st.statusBad ? ' error' : '') }, [st.status]));
    return h('section', { class: 'card detail' }, kids);
  }

  function peopleCard() {
    var chips = people().map(function (p) {
      return h('span', { class: 'chip' + (p.id === 'me' ? ' me' : '') }, [
        p.id === 'me' ? 'You' : p.name,
        p.id === 'me' ? null : h('button', { type: 'button', class: 'chip-x', 'aria-label': 'Remove ' + p.name, onclick: function () { removePerson(p.id); } }, ['×'])
      ]);
    });
    var input = h('input', {
      type: 'text', id: 'person-input', placeholder: 'Type a name', value: st.typed,
      autocomplete: 'off', autocapitalize: 'words', enterkeyhint: 'done'
    });
    input.addEventListener('input', function () { st.typed = input.value; suggest(input.value); });
    input.addEventListener('focus', function () { suggest(input.value); });
    input.addEventListener('keydown', function (e) {
      if (e.key !== 'Enter') return;
      e.preventDefault();
      var exact = st.suggestions.filter(function (p) { return key(p.name) === key(input.value); })[0];
      var first = st.suggestions[0];
      // Enter takes the exact match, else the only suggestion, else what you typed.
      addPerson(exact ? exact.name : (input.value.trim() && st.suggestions.length === 1 ? first.name : input.value));
    });
    var hasContacts = 'contacts' in navigator && navigator.contacts && navigator.contacts.select;
    return h('section', { class: 'card' }, [
      h('div', { class: 'card-head' }, [
        h('h2', {}, ['Who was there']),
        hasContacts ? h('button', { type: 'button', class: 'small-btn', onclick: fromContacts }, ['From contacts']) : null
      ]),
      h('div', { class: 'chips' }, chips),
      h('div', { class: 'person-add' }, [
        h('label', {}, ['Add someone', input]),
        h('ul', { class: 'suggest', id: 'person-suggest' })
      ])
    ]);
  }

  function drawSuggestions() {
    var box = document.getElementById('person-suggest');
    if (!box) return;
    box.textContent = '';
    var typed = st.typed.trim();
    var exact = st.suggestions.some(function (p) { return key(p.name) === key(typed); });
    st.suggestions.forEach(function (p) {
      box.appendChild(h('li', {}, [
        h('button', { type: 'button', class: 'suggest-pick', onclick: function () { addPerson(p.name); } }, [
          h('span', { class: 'avatar' }, [p.name.charAt(0).toUpperCase()]),
          h('span', { class: 'grow' }, [p.name]),
          h('span', { class: 'muted small' }, [p.uses === 1 ? 'once' : p.uses + ' times'])
        ]),
        h('button', { type: 'button', class: 'chip-x', title: 'Stop suggesting ' + p.name, 'aria-label': 'Stop suggesting ' + p.name, onclick: function () { forget(p); } }, ['×'])
      ]));
    });
    if (typed && !exact && !onSheet(typed)) {
      box.appendChild(h('li', {}, [
        h('button', { type: 'button', class: 'suggest-pick', onclick: function () { addPerson(typed); } }, [
          h('span', { class: 'avatar add' }, ['+']),
          h('span', { class: 'grow' }, ['Add “' + typed + '”'])
        ])
      ]));
    }
  }

  function moneyInput(i) {
    var l = lines()[i];
    var input = h('input', {
      type: 'text', inputmode: 'decimal', class: 'price', 'aria-label': 'Price',
      value: l.cents ? plain(l.cents) : '', placeholder: '0.00', autocomplete: 'off'
    });
    input.addEventListener('input', function () {
      var c = parseMoney(input.value);
      var ok = c !== null || input.value.trim() === '';
      input.classList.toggle('bad', !ok);
      if (!ok) return;
      c = c || 0;
      lines()[i].cents = lines()[i].kind === 'discount' ? -Math.abs(c) : c;
      changed();
    });
    return input;
  }

  function nameInput(i, placeholder) {
    var input = h('input', { type: 'text', class: 'line-name', value: lines()[i].name, placeholder: placeholder, 'data-name': String(i), 'aria-label': 'Name', maxlength: '120' });
    input.addEventListener('input', function () { lines()[i].name = input.value; changed(); });
    return input;
  }

  function gridCard() {
    var ps = people();
    var head = h('tr', {}, [h('th', { class: 'col-item' }, ['Item']), h('th', { class: 'col-price' }, ['Price'])]
      .concat(ps.map(function (p) { return h('th', { class: 'col-person' + (p.id === 'me' ? ' me' : '') }, [p.id === 'me' ? 'You' : p.name]); }))
      .concat([h('th', { class: 'col-act' }, [])]));

    var body = [];
    lines().forEach(function (l, i) {
      if (l.kind !== 'item') return;
      var cells = ps.map(function (p) {
        var w = (l.shares || {})[p.id] || 0;
        var b = h('button', {
          type: 'button', class: 'cell' + (w ? ' on' : '') + (p.id === 'me' ? ' me' : ''),
          'aria-label': (p.id === 'me' ? 'You' : p.name) + ': ' + (w ? weightLabel(w) + ' share' : 'not sharing'),
          onclick: function () { cycle(i, p.id); },
          oncontextmenu: function (e) { e.preventDefault(); askWeight(i, p.id, p.id === 'me' ? 'you' : p.name); }
        }, [h('span', { class: 'w' }, [weightLabel(w) || '+']), h('span', { class: 'a', 'data-cell': i + ':' + p.id })]);
        return h('td', { class: 'col-person' }, [b]);
      });
      body.push(h('tr', { 'data-line': String(i) }, [
        h('td', { class: 'col-item' }, [nameInput(i, 'Item')]),
        h('td', { class: 'col-price' }, [moneyInput(i)])
      ].concat(cells).concat([h('td', { class: 'col-act' }, [
        h('button', { type: 'button', class: 'mini', title: 'Everyone shares this', onclick: function () { everyone(i); } }, ['All']),
        h('button', { type: 'button', class: 'mini x', 'aria-label': 'Delete line', onclick: function () { removeLine(i); } }, ['×'])
      ])])));
    });
    body.push(h('tr', { class: 'add-row' }, [h('td', { colspan: String(ps.length + 3) }, [
      h('button', { type: 'button', class: 'small-btn', onclick: function () { addLine('item'); } }, ['+ Item']),
      lines().some(function (l) { return l.kind === 'item'; }) && ps.length > 1
        ? h('button', { type: 'button', class: 'small-btn', onclick: evenly }, ['Everyone shares everything']) : null
    ])]));

    var extras = [];
    lines().forEach(function (l, i) {
      if (l.kind === 'item') return;
      extras.push(h('tr', { class: 'extra' }, [
        h('td', { class: 'col-item' }, [h('span', { class: 'kind' }, [KINDS[l.kind]]), nameInput(i, KINDS[l.kind])]),
        h('td', { class: 'col-price' }, [moneyInput(i)])
      ].concat(ps.map(function (p) {
        return h('td', { class: 'col-person num muted' }, [h('span', { 'data-cell': i + ':' + p.id })]);
      })).concat([h('td', { class: 'col-act' }, [
        h('button', { type: 'button', class: 'mini x', 'aria-label': 'Delete line', onclick: function () { removeLine(i); } }, ['×'])
      ])])));
    });
    extras.push(h('tr', { class: 'add-row' }, [h('td', { colspan: String(ps.length + 3) }, ['tax', 'tip', 'fee', 'discount'].map(function (k) {
      return h('button', { type: 'button', class: 'small-btn', onclick: function () { addLine(k); } }, ['+ ' + KINDS[k]]);
    }))]));

    var foot = h('tr', { class: 'totals' }, [
      h('th', { class: 'col-item' }, ['Total']),
      h('td', { class: 'col-price num', id: 'bill-total' })
    ].concat(ps.map(function (p) {
      return h('td', { class: 'col-person num' + (p.id === 'me' ? ' me' : '') }, [h('strong', { 'data-total': p.id })]);
    })).concat([h('td', { class: 'col-act' })]));

    return h('section', { class: 'card grid-card' }, [
      h('div', { class: 'card-head' }, [h('h2', {}, ['Who had what'])]),
      h('p', { class: 'muted small hint' }, ['Tap a box to share an item: once for 1×, again for 2× or 3×, once more to clear. Press and hold to type a share like 0.5. Tax, tip and fees split by what each person had.']),
      h('div', { class: 'grid-scroll' }, [
        h('table', { class: 'split-grid' }, [
          h('thead', {}, [head]),
          h('tbody', {}, body),
          h('tbody', { class: 'extras' }, extras),
          h('tfoot', {}, [foot])
        ])
      ])
    ]);
  }

  // Fill in every computed amount, and the save section, without touching inputs.
  function numbers() {
    var c = st.computed, d = st.data;
    if (!c) return;
    var ps = people();
    root.querySelectorAll('[data-cell]').forEach(function (el) {
      var parts = el.getAttribute('data-cell').split(':');
      var li = parseInt(parts[0], 10);
      var pi = -1;
      ps.forEach(function (p, k) { if (p.id === parts[1]) pi = k; });
      var row = c.cells[li];
      var v = row && pi >= 0 ? row[pi] : 0;
      el.textContent = v ? fmt(v) : '';
    });
    root.querySelectorAll('[data-total]').forEach(function (el) {
      var pid = el.getAttribute('data-total');
      var p = c.people.filter(function (x) { return x.id === pid; })[0];
      el.textContent = p ? fmt(p.total) : '';
    });
    root.querySelectorAll('tr[data-line]').forEach(function (tr) {
      tr.classList.toggle('unassigned', c.unassigned.indexOf(parseInt(tr.getAttribute('data-line'), 10)) >= 0);
    });
    var bt = document.getElementById('bill-total');
    if (bt) bt.textContent = fmt(c.total);

    var foot = document.getElementById('split-foot');
    if (!foot) return;
    foot.textContent = '';
    var charge = d.transaction.amount_cents;
    var box = [];
    if (lines().length && c.total !== charge) {
      var diff = charge - c.total;
      box.push(h('div', { class: 'note warn' }, [
        'The bill comes to ' + fmt(c.total) + ' but your card was charged ' + fmt(charge) + '. ',
        diff > 0 && !lines().some(function (l) { return l.kind === 'tip'; })
          ? h('button', { type: 'button', class: 'link-btn', onclick: function () { addDifferenceAsTip(diff); } }, ['Add the ' + fmt(diff) + ' difference as tip'])
          : null
      ]));
    }
    c.problems.forEach(function (p) { box.push(h('div', { class: 'note' }, [p])); });

    var others = c.people.filter(function (p) { return p.id !== 'me' && p.total !== 0; });
    var summary = c.problems.length ? null : h('p', { class: 'muted' }, [
      h('strong', {}, ['Your share ' + fmt(c.my_share)]),
      ' counts toward your budget instead of ' + fmt(charge) + '. ',
      others.length
        ? others.map(function (p) { return p.name + ' owes ' + fmt(p.total); }).join(', ') + '. After saving you can copy each amount into Splitwise.'
        : 'Nobody else has a share yet.'
    ]);
    var saved = d.saved;
    box.push(h('section', { class: 'card' }, [
      summary,
      saved && !saved.unsaved_changes ? h('p', { class: 'muted small' }, ['Saved.']) : null,
      h('div', { class: 'stack' }, [
        h('button', { type: 'button', class: 'primary wide', disabled: st.busy || c.problems.length > 0, onclick: save }, [saved ? 'Save changes' : 'Save split']),
        saved ? h('button', { type: 'button', class: 'danger wide', disabled: st.busy, onclick: removeSplit }, ['Remove split']) : null
      ])
    ]));
    box.forEach(function (b) { foot.appendChild(b); });
  }

  // Close the suggestions when you tap elsewhere.
  document.addEventListener('click', function (e) {
    if (!e.target.closest || e.target.closest('.person-add')) return;
    st.suggestions = [];
    drawSuggestions();
  });

  load();
})();
