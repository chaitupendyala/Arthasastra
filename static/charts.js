// Draws the charts on Home and Trends as SVG from each element's data-json.
// Colours come from app.css, so light and dark mode need no redraw.
(function () {
  'use strict';
  var NS = 'http://www.w3.org/2000/svg';
  var MONTHS = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec'];
  var hidden = function () { return document.documentElement.classList.contains('private'); };

  function usd(cents) {
    if (hidden()) return '***';
    return (cents < 0 ? '-$' : '$') + Math.round(Math.abs(cents) / 100).toLocaleString('en-US');
  }
  function signed(cents) { return hidden() ? '***' : (cents > 0 ? '+' : '') + usd(cents); }
  function short(cents) {
    if (hidden()) return '';
    var d = Math.abs(cents) / 100, s = cents < 0 ? '-$' : '$';
    if (d >= 1e6) return s + +(d / 1e6).toFixed(2) + 'M';
    if (d >= 1000) return s + +(d / 1000).toFixed(1) + 'k';
    return s + Math.round(d);
  }
  function day(iso) { var p = iso.split('-'); return MONTHS[p[1] - 1] + ' ' + +p[2]; }

  function el(parent, name, attrs, text) {
    var e = document.createElementNS(NS, name);
    for (var k in attrs) e.setAttribute(k, attrs[k]);
    if (text != null) e.textContent = text;
    parent.appendChild(e);
    return e;
  }
  function html(parent, name, cls, text) {
    var e = document.createElement(name);
    if (cls) e.className = cls;
    if (text != null) e.textContent = text;
    parent.appendChild(e);
    return e;
  }

  // Round steps that cover min..max in about four intervals.
  function scale(min, max) {
    if (max <= min) max = min + 100;
    var raw = (max - min) / 4, mag = Math.pow(10, Math.floor(Math.log10(raw)));
    var step = [1, 2, 2.5, 5, 10].map(function (m) { return m * mag; }).find(function (s) { return s >= raw * 0.999; });
    var lo = Math.floor(min / step) * step, hi = Math.ceil(max / step) * step, ticks = [];
    for (var v = lo; v <= hi + step / 2; v += step) ticks.push(v);
    return { lo: lo, hi: hi, ticks: ticks };
  }

  function legend(box, items) {
    var l = html(box, 'div', 'chart-legend');
    items.forEach(function (i) { var s = html(l, 'span'); html(s, 'i', i[0]); s.appendChild(document.createTextNode(i[1])); });
  }

  // Frame with a y axis; returns the svg and its two scales.
  function frame(box, s, label) {
    var w = Math.max(260, box.clientWidth), h = 200, left = hidden() ? 8 : 52, right = 12, top = 10, bottom = 24;
    var svg = el(box, 'svg', { viewBox: '0 0 ' + w + ' ' + h, width: w, height: h, role: 'img', 'aria-label': label });
    var y = function (v) { return top + (s.hi - v) / (s.hi - s.lo) * (h - top - bottom); };
    s.ticks.forEach(function (t) {
      el(svg, 'line', { x1: left, x2: w - right, y1: y(t), y2: y(t), 'class': t === 0 ? 'c-base' : 'c-grid' });
      el(svg, 'text', { x: left - 8, y: y(t) + 4, 'text-anchor': 'end' }, short(t));
    });
    return { svg: svg, y: y, w: w, h: h, left: left, right: w - right, top: top, bottom: h - bottom };
  }

  // Shows `rows(i)` for the nearest of `n` columns under the pointer.
  function hover(box, f, n, xAt, rows, line) {
    var tip = html(box, 'div', 'chart-tip');
    tip.hidden = true;
    var rule = line && el(f.svg, 'line', { y1: f.top, y2: f.bottom, 'class': 'c-rule', visibility: 'hidden' });
    function move(ev) {
      var r = f.svg.getBoundingClientRect(), px = (ev.clientX - r.left) * f.w / r.width, best = 0;
      for (var i = 1; i < n; i++) if (Math.abs(xAt(i) - px) < Math.abs(xAt(best) - px)) best = i;
      tip.textContent = '';
      rows(best).forEach(function (t, k) { html(tip, 'div', k ? '' : 'muted', t); });
      tip.hidden = false;
      var x = xAt(best) * r.width / f.w;
      tip.style.left = Math.min(Math.max(0, x - tip.offsetWidth / 2), r.width - tip.offsetWidth) + 'px';
      tip.style.top = (r.top - box.getBoundingClientRect().top) + 'px';
      if (rule) { rule.setAttribute('x1', xAt(best)); rule.setAttribute('x2', xAt(best)); rule.setAttribute('visibility', 'visible'); }
    }
    function out() { tip.hidden = true; if (rule) rule.setAttribute('visibility', 'hidden'); }
    f.svg.addEventListener('pointermove', move);
    f.svg.addEventListener('pointerdown', move);
    f.svg.addEventListener('pointerleave', out);
  }

  function path(vals, x, y) {
    return vals.map(function (v, i) { return (i ? 'L' : 'M') + x(i).toFixed(1) + ' ' + y(v).toFixed(1); }).join('');
  }

  var draw = {
    pace: function (box, d) {
      var all = d.this_cents.concat(d.prev_cents), n = Math.max(d.prev_cents.length, d.this_cents.length, 28);
      legend(box, [['k-line c1', d.label], ['k-line dotted', d.prev_label]]);
      var last = d.this_cents.length - 1;
      var f = frame(box, scale(Math.min.apply(null, all.concat(0)), Math.max.apply(null, all)),
        d.label + ' spending is ' + usd(d.this_cents[last]) + ' by day ' + (last + 1) + '. ' + d.prev_label + ' ended at ' + usd(d.prev_cents[d.prev_cents.length - 1]) + '.');
      var x = function (i) { return f.left + 4 + i / (n - 1) * (f.right - f.left - 8); };
      [1, 8, 15, 22, 29].forEach(function (k) { if (k <= n) el(f.svg, 'text', { x: x(k - 1), y: f.h - 6, 'text-anchor': 'middle' }, k); });
      if (d.comparable) el(f.svg, 'path', { d: path(d.prev_cents, x, f.y), 'class': 'c-line c-prev' });
      el(f.svg, 'path', { d: path(d.this_cents, x, f.y), 'class': 'c-line c-this' });
      el(f.svg, 'circle', { cx: x(last), cy: f.y(d.this_cents[last]), r: 4.5, 'class': 'c-dot' });
      hover(box, f, n, x, function (i) {
        var r = ['Day ' + (i + 1)];
        if (i <= last) r.push(d.label + ' ' + usd(d.this_cents[i]));
        if (i < d.prev_cents.length) r.push(d.prev_label + ' ' + usd(d.prev_cents[i]));
        return r;
      }, true);
    },

    months: function (box, d) {
      // Bar heights alone would show how much of your income you spend.
      if (hidden()) { html(box, 'p', 'muted', 'Hidden while amounts are hidden.'); return; }
      legend(box, [['k-box c2', 'Income'], ['k-box c1', 'Spent']]);
      var all = [0];
      d.forEach(function (m) { all.push(m.income_cents, m.spent_cents); });
      var f = frame(box, scale(Math.min.apply(null, all), Math.max.apply(null, all)),
        'By month: ' + d.map(function (m) { return m.label + ' income ' + usd(m.income_cents) + ', spent ' + usd(m.spent_cents); }).join('; ') + '.');
      var slot = (f.right - f.left) / d.length, bw = Math.min(16, slot * 0.36);
      var x = function (i) { return f.left + slot * (i + 0.5); };
      function bar(cx, v, cls) {
        var y0 = f.y(0), y1 = f.y(v), r = Math.min(4, bw / 2, Math.abs(y1 - y0)), s = v < 0 ? -1 : 1;
        if (!v) return;
        el(f.svg, 'path', { 'class': cls, d: 'M' + cx + ' ' + y0 + 'V' + (y1 + s * r) + 'Q' + cx + ' ' + y1 + ' ' + (cx + r) + ' ' + y1 + 'H' + (cx + bw - r) + 'Q' + (cx + bw) + ' ' + y1 + ' ' + (cx + bw) + ' ' + (y1 + s * r) + 'V' + y0 + 'Z' });
      }
      d.forEach(function (m, i) {
        bar(x(i) - bw - 1, m.income_cents, 'f2');
        bar(x(i) + 1, m.spent_cents, 'f1');
        if (slot > 30 || (d.length - 1 - i) % 2 === 0) el(f.svg, 'text', { x: x(i), y: f.h - 6, 'text-anchor': 'middle' }, m.label);
      });
      hover(box, f, d.length, x, function (i) {
        var m = d[i], left = m.income_cents - m.spent_cents;
        return [m.label + ' ' + m.month.slice(0, 4) + (i === d.length - 1 ? ' so far' : ''), 'Income ' + usd(m.income_cents), 'Spent ' + usd(m.spent_cents), (left < 0 ? 'Over ' : 'Left ') + usd(Math.abs(left))];
      });
    },

    categories: function (box, d) {
      legend(box, [['k-box c3', 'More than usual'], ['k-box c1', 'Less than usual']]);
      var max = Math.max.apply(null, d.map(function (c) { return Math.abs(c.diff_cents); }));
      var list = html(box, 'ul', 'vs');
      d.forEach(function (c) {
        var li = html(list, 'li');
        li.title = usd(c.spent_cents) + ' this month, usually ' + usd(c.usual_cents) + ' by now';
        html(li, 'span', 'vs-name', c.name);
        var t = html(li, 'span', 'vs-track'), b = html(t, 'i', c.diff_cents > 0 ? 'more' : 'less');
        b.style.width = Math.max(1, Math.abs(c.diff_cents) / max * 50) + '%';
        html(li, 'span', 'vs-amt', signed(c.diff_cents));
      });
    },

    networth: function (box, d) {
      var vals = d.map(function (p) { return p.cents; }), t = d.map(function (p) { return Date.parse(p.date); });
      var min = Math.min.apply(null, vals), max = Math.max.apply(null, vals), pad = Math.max((max - min) * 0.1, Math.abs(max) * 0.005, 100);
      var f = frame(box, scale(min - pad, max + pad), 'Net worth from ' + usd(vals[0]) + ' on ' + day(d[0].date) + ' to ' + usd(vals[vals.length - 1]) + ' on ' + day(d[d.length - 1].date) + '.');
      var x = function (i) { return f.left + 4 + (t[i] - t[0]) / (t[t.length - 1] - t[0]) * (f.right - f.left - 8); };
      el(f.svg, 'path', { d: path(vals, x, f.y) + 'V' + f.bottom + 'H' + x(0) + 'Z', 'class': 'c-area' });
      el(f.svg, 'path', { d: path(vals, x, f.y), 'class': 'c-line c-this' });
      el(f.svg, 'circle', { cx: x(d.length - 1), cy: f.y(vals[d.length - 1]), r: 4.5, 'class': 'c-dot' });
      el(f.svg, 'text', { x: x(0), y: f.h - 6 }, day(d[0].date));
      el(f.svg, 'text', { x: x(d.length - 1), y: f.h - 6, 'text-anchor': 'end' }, 'Today');
      hover(box, f, d.length, x, function (i) { return [day(d[i].date), usd(vals[i])]; }, true);
    }
  };

  function all() {
    document.querySelectorAll('.chart').forEach(function (box) {
      box.textContent = '';
      draw[box.getAttribute('data-chart')](box, JSON.parse(box.getAttribute('data-json')));
    });
  }
  all();
  document.addEventListener('artha:amounts', all);
  var width = window.innerWidth;
  window.addEventListener('resize', function () { if (window.innerWidth !== width) { width = window.innerWidth; all(); } });
})();
