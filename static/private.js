// Tap net worth, spent, income or left over to show *** in place of amounts.
// Loaded in <head> so hidden amounts never flash up while a page loads.
// The choice is kept per device until you tap again.
(function () {
  'use strict';
  var KEY = 'artha_hide_amounts';
  var root = document.documentElement;
  var hidden = false;

  function read() {
    try { return localStorage.getItem(KEY) === '1'; } catch (e) { return hidden; }
  }

  function apply(on) {
    hidden = on;
    root.classList.toggle('private', on);
    document.dispatchEvent(new Event('artha:amounts')); // charts redraw
    document.querySelectorAll('[data-hide-amounts]').forEach(function (b) {
      b.setAttribute('aria-pressed', on ? 'true' : 'false');
      b.title = on ? 'Show amounts' : 'Hide amounts';
    });
  }

  apply(read());
  document.addEventListener('DOMContentLoaded', function () { apply(hidden); });
  // Coming back with the back button, or a change in another tab.
  window.addEventListener('pageshow', function () { apply(read()); });
  window.addEventListener('storage', function (ev) { if (ev.key === KEY || ev.key === null) apply(read()); });

  document.addEventListener('click', function (ev) {
    if (!ev.target.closest || !ev.target.closest('[data-hide-amounts]')) return;
    var on = !hidden;
    try { localStorage.setItem(KEY, on ? '1' : '0'); } catch (e) {}
    apply(on);
  });
})();
