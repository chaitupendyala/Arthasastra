// Plaid Link glue: open Link, send the public token to the server, and
// finish OAuth bank logins after the redirect back.
(function () {
  'use strict';
  var STORE = 'artha_link';

  function status(msg) {
    var el = document.getElementById('link-status');
    if (el) el.textContent = msg || '';
  }

  function post(url, body) {
    return fetch(url, {
      method: 'POST',
      credentials: 'same-origin',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify(body)
    }).then(function (r) {
      return r.text().then(function (t) {
        if (!r.ok) throw new Error(t || ('HTTP ' + r.status));
        return t ? JSON.parse(t) : {};
      });
    });
  }

  function start(token, itemId, receivedRedirectUri) {
    if (!window.Plaid) { status('Could not load Plaid Link. Check the internet connection.'); return; }
    var config = {
      token: token,
      onSuccess: function (publicToken, metadata) {
        try { localStorage.removeItem(STORE); } catch (e) {}
        status('Saving…');
        var call = itemId
          ? post('/api/relinked', { item_id: itemId })
          : post('/api/exchange', { public_token: publicToken, institution_name: (metadata && metadata.institution && metadata.institution.name) || '' });
        call.then(function () {
          window.location.href = '/connections';
        }).catch(function (e) { status('Linking failed: ' + e.message); });
      },
      onExit: function (err) {
        try { localStorage.removeItem(STORE); } catch (e) {}
        if (err) status((err.display_message || err.error_message || 'Link closed') + '');
        else status('');
      }
    };
    if (receivedRedirectUri) config.receivedRedirectUri = receivedRedirectUri;
    window.Plaid.create(config).open();
  }

  function open(itemId) {
    status('Opening Plaid…');
    post('/api/link-token', { item_id: itemId || null }).then(function (r) {
      try { localStorage.setItem(STORE, JSON.stringify({ token: r.link_token, item_id: itemId || null })); } catch (e) {}
      status('');
      start(r.link_token, itemId || null, null);
    }).catch(function (e) { status(e.message); });
  }

  function resumeOAuth() {
    var saved = null;
    try { saved = JSON.parse(localStorage.getItem(STORE) || 'null'); } catch (e) {}
    if (!saved || !saved.token) { status('This link session expired. Go back to Banks and start again.'); return; }
    start(saved.token, saved.item_id, window.location.href);
  }

  document.addEventListener('click', function (ev) {
    var t = ev.target.closest && ev.target.closest('[data-link],[data-relink]');
    if (!t) return;
    ev.preventDefault();
    open(t.hasAttribute('data-relink') ? parseInt(t.getAttribute('data-relink'), 10) : null);
  });

  document.addEventListener('submit', function (ev) {
    var msg = ev.target.getAttribute && ev.target.getAttribute('data-confirm');
    if (msg && !window.confirm(msg)) ev.preventDefault();
  });

  // Budgets page: "Use 3-month avg" fills in the limit field.
  document.addEventListener('click', function (ev) {
    var b = ev.target.closest && ev.target.closest('[data-fill]');
    if (!b) return;
    var input = document.getElementById(b.getAttribute('data-fill'));
    if (input) { input.value = b.getAttribute('data-value'); input.focus(); }
  });

  // Split bills: copy amounts for Splitwise, tick people off as you go.
  function copyText(text) {
    if (navigator.clipboard && window.isSecureContext) return navigator.clipboard.writeText(text);
    // Plain http (on the LAN): the old way still works.
    var t = document.createElement('textarea');
    t.value = text;
    t.setAttribute('readonly', '');
    t.style.position = 'fixed';
    t.style.opacity = '0';
    document.body.appendChild(t);
    t.select();
    var ok = false;
    try { ok = document.execCommand('copy'); } catch (e) {}
    document.body.removeChild(t);
    return ok ? Promise.resolve() : Promise.reject(new Error('copy failed'));
  }

  function markDone(person, done) {
    var list = document.querySelector('.owed[data-txn]');
    if (!list || !person) return;
    var box = list.querySelector('.owed-done[data-person="' + person + '"]');
    if (box) {
      box.checked = done;
      box.closest('li').classList.toggle('done', done);
    }
    post('/api/v1/transactions/' + list.getAttribute('data-txn') + '/split/done', { person: person, done: done }).catch(function () {});
  }

  document.addEventListener('click', function (ev) {
    var b = ev.target.closest && ev.target.closest('[data-copy]');
    if (!b) return;
    var label = b.textContent;
    copyText(b.getAttribute('data-copy')).then(function () {
      b.textContent = 'Copied';
      setTimeout(function () { b.textContent = label; }, 1500);
      if (b.hasAttribute('data-person')) markDone(b.getAttribute('data-person'), true);
    }).catch(function () {
      window.prompt('Copy this:', b.getAttribute('data-copy'));
    });
  });

  document.addEventListener('change', function (ev) {
    var box = ev.target;
    if (box.classList && box.classList.contains('owed-done')) markDone(box.getAttribute('data-person'), box.checked);
  });

  window.ArthaLink = { open: open, resumeOAuth: resumeOAuth };
})();
