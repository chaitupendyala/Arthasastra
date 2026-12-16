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

  window.ArthaLink = { open: open, resumeOAuth: resumeOAuth };
})();
