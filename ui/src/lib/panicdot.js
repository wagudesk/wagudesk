// The "working" animation: a dot lost in a circle you cannot see. It traces a
// mood (triangle, square, circle, pentacle, infinity, lost, puzzled) with 1 to 6
// dots as far apart as they can be, at a tempo that drifts (a mood lasts MOOD_MIN s at least),
// and now and then panics: one shared shove
// for every dot, its strength drawn as 1/x², so the stronger the rarer.
// Tuned in a standalone demo (2026-12-10). Used by PanicDot.svelte.

const NS = 'http://www.w3.org/2000/svg';
const R = 40, DOT = 6.5, TRAIL = 12, INK = 90;
// a mood lasts this long at least (seconds), however fast the tempo
const MOOD_MIN = 3;
// the tempo: how fast the moods are traced, drifting between these, a new goal every few seconds
const TEMPO = [.95, 2.1];
const reduced = typeof matchMedia === 'function' && matchMedia('(prefers-reduced-motion: reduce)').matches;
const rand = (a, b) => a + Math.random() * (b - a);
const lerp = (a, b, t) => a + (b - a) * t;
const smooth = (t) => t * t * (3 - 2 * t);
const expo = (mean) => -Math.log(1 - Math.random()) * mean;
const el = (tag, attrs, parent) => {
  const e = document.createElementNS(NS, tag);
  for (const k in attrs) e.setAttribute(k, attrs[k]);
  parent && parent.appendChild(e);
  return e;
};

// ---- moods: each returns waypoints in unit space [x, y, dur, pause, ease] + how to place them
// n vertices, visited `step` at a time: (3,1) triangle, (4,1) square, (5,2) pentacle
const polygon = (n, step = 1, lapsMin = 2, lapsMax = 4) => () => {
  const laps = Math.floor(rand(lapsMin, lapsMax)), seg = rand(.55, .95), pts = [];
  for (let l = 0; l < laps; l++)
    for (let i = 1; i <= n; i++) {
      const a = -Math.PI / 2 + i * step * 2 * Math.PI / n;
      pts.push([Math.cos(a), Math.sin(a), seg, Math.random() < .3 ? rand(.05, .3) : 0, 'smooth']);
    }
  return { pts, perLap: n, scale: rand(.45, .7), rot: rand(0, 360), mirror: Math.random() < .5 };
};
// a trace = polyline + cumulated arc lengths; along() gives the point at arc length s
const trace = (V, closed) => {
  const pts = closed ? [...V, V[0]] : V, cum = [0];
  for (let i = 1; i < pts.length; i++) cum.push(cum[i - 1] + Math.hypot(pts[i][0] - pts[i - 1][0], pts[i][1] - pts[i - 1][1]));
  return { pts, cum, L: cum[cum.length - 1], closed };
};
const along = (sh, s) => {
  s = sh.closed ? ((s % sh.L) + sh.L) % sh.L : Math.max(0, Math.min(sh.L, s));
  const { pts, cum } = sh;
  let i = 1;
  while (i < cum.length - 1 && cum[i] < s) i++;
  const u = (s - cum[i - 1]) / (cum[i] - cum[i - 1] || 1);
  return [lerp(pts[i - 1][0], pts[i][0], u), lerp(pts[i - 1][1], pts[i][1], u)];
};

const MOODS = {
  triangle: { label: 'triangle', make: polygon(3) },
  carre: { label: 'carré', make: polygon(4) },
  cercle: {
    label: 'cercle',
    make: () => {
      const laps = Math.floor(rand(1, 3)), N = 40, per = rand(2.4, 4) / N, pts = [];
      for (let i = 1; i <= laps * N; i++) { const t = i / N * 2 * Math.PI; pts.push([Math.cos(t), Math.sin(t), per, 0, 'linear']); }
      return { pts, perLap: N, scale: rand(.5, .75), rot: rand(0, 360), mirror: Math.random() < .5 };
    },
  },
  pentacle: { label: 'pentacle', weight: .3, make: polygon(5, 2, 1, 3) },
  infini: {
    label: 'infini',
    make: () => {
      const laps = Math.floor(rand(2, 4)), N = 36, per = rand(2.6, 4) / N, pts = [];
      for (let i = 1; i <= laps * N; i++) {
        const t = i / N * 2 * Math.PI;
        pts.push([1.15 * Math.sin(t), .62 * Math.sin(t) * Math.cos(t) * 2, per, 0, 'linear']);
      }
      return { pts, perLap: N, scale: rand(.5, .65), rot: rand(-35, 35) + (Math.random() < .3 ? 90 : 0), mirror: Math.random() < .5 };
    },
  },
  perdu: {
    label: 'perdu',
    flinchy: true,
    make: () => {
      const pts = []; let x = rand(-.3, .3), y = rand(-.3, .3), h = rand(0, 6.3);
      for (let i = 0, n = Math.floor(rand(6, 11)); i < n; i++) {
        h += rand(-1.4, 1.4);
        const s = rand(.2, .45);
        x += s * Math.cos(h); y += s * Math.sin(h);
        const d = Math.hypot(x, y);
        if (d > .9) { x *= .9 / d; y *= .9 / d; h += Math.PI * .8; }
        pts.push([x, y, rand(1.1, 2.4), Math.random() < .35 ? rand(.4, 1.6) : 0, 'smooth']);
      }
      return { pts, scale: .8, rot: 0, mirror: false, center: false };
    },
  },
  perplexe: {
    label: 'perplexe',
    make: () => {
      const pts = [], cy = -.32, r = .34;
      // the hook of the "?", clockwise over the top
      for (let i = 0; i <= 10; i++) {
        const a = (200 + i * 24) * Math.PI / 180;
        pts.push([r * Math.cos(a), cy + r * Math.sin(a), i ? .11 : .7, i ? 0 : .25, i ? 'linear' : 'smooth']);
      }
      pts.push([0, .22, .45, .7, 'smooth']);          // the stem, then think
      pts.push([0, .62, .22, .9, 'smooth']);          // hop onto the dot
      for (let i = 0, n = Math.floor(rand(1, 3)); i < n; i++) {   // look around
        pts.push([-.2, .6, rand(.3, .45), rand(.3, .6), 'smooth']);
        pts.push([.2, .6, rand(.4, .55), rand(.3, .6), 'smooth']);
      }
      pts.push([0, .62, .3, .5, 'smooth']);
      return { pts, scale: rand(.65, .8), rot: rand(-14, 14), mirror: false };
    },
  },
};
const MOOD_KEYS = Object.keys(MOODS);

// how many dots (1 to 6): draw weights, roughly the share of time on screen (a dot lost in a
// crisis and staggered spawns shift it a little towards fewer)
const COUNT_W = [.15, .15, .15, .18, .18, .19];
const drawCount = () => { let r = Math.random(); return COUNT_W.findIndex((w) => (r -= w) < 0) + 1 || COUNT_W.length; };

export class PanicDot {
  constructor(svg, { trail = true, ink = false } = {}) {
    svg.classList.add('pd');
    this.svg = svg;
      this.ink = ink ? [.22, .11, .045].map((o) => el('polyline', { class: 'ink', opacity: o }, svg)) : [];
    this.flashes = Array.from({ length: 4 }, () => ({ e: el('path', { class: 'flash' }, svg), t: 0 }));
    const tg = el('g', { class: 'trail' }, svg);
    this.trail = trail ? Array.from({ length: TRAIL }, (_, i) => el('circle', { r: DOT * (1 - i / TRAIL * .7), opacity: 0 }, tg)) : [];
    this.halo = el('circle', { class: 'halo', r: DOT * 2.2, opacity: .12 }, svg);
    this.g = el('g', {}, svg);
    el('ellipse', { class: 'calm', rx: DOT, ry: DOT }, this.g);
    this.hot = el('ellipse', { class: 'hot', rx: DOT, ry: DOT, opacity: 0 }, this.g);
    this.dots = [...this.g.children];

    this.p = [0, 0]; this.v = [0, 0];
    this.hist = [];
    this.panic = 0; this.peak = 0; this.eventEnd = 0; this.rise = 9;
    this.t = 0;
    this.panicTarget = [0, 0]; this.nextPanicTarget = 0;
    this.flashI = 0;
    this.mood = null;
    this.followers = [];
    this.want = 1; this.nextSpawn = 0; this.nextCount = rand(3, 8);
    this.s = 0; this.D = [0, 0]; this.J = [0, 0]; this.k = 45; this.c = 10.5;
    this.tempo = rand(1.2, 1.6); this.tempoGoal = this.tempo; this.nextTempo = rand(2, 5);
    this.moodSince = 0;
    this.moodKey = 'pentacle'; this.nextMood();   // weighted first pick, not the pentacle
    this.scheduleNext(rand(.8, 3));
  }

  // place a mood's unit waypoints in the circle
  setMood(key) {
    this.moodKey = key;
    this.moodSince = this.t;
    const m = MOODS[key].make();
    const spd = rand(.8, 1.25);
    const rot = m.rot * Math.PI / 180, co = Math.cos(rot), si = Math.sin(rot), S = R * m.scale;
    const room = Math.max(0, R - DOT - S * 1.2);
    const off = m.center === false ? [0, 0] : [rand(-room, room) * .6, rand(-room, room) * .6];
    const dir = m.mirror ? -1 : 1;
    this.path = m.pts.map(([x, y, dur, pause, ease]) => {
      x *= dir;
      return { p: [off[0] + S * (x * co - y * si), off[1] + S * (x * si + y * co)], dur: dur / spd, pause, ease };
    });
    // first leg = the transition: a slow glide to the start (longer when it is far), then a short rest
    this.from = [this.p[0], this.p[1]];
    const far = Math.hypot(this.path[0].p[0] - this.p[0], this.path[0].p[1] - this.p[1]) / R;
    this.path[0] = { ...this.path[0], dur: Math.max(1.2, 1 + far * 1.6), pause: Math.max(this.path[0].pause, .35), ease: 'smooth' };
    this.blend = 0;
    for (const f of this.followers ?? []) f.q0 = f.lastQ ?? [f.p[0], f.p[1]];   // companions glide from where they were
    this.seg = 0; this.segT = 0;
    // how many dots for this mood (1 to 6) and how far apart on the trace
    if (!reduced) {
      this.pendingWant = drawCount();   // applied once the transition is over
    }
    // the trace the companions ride: closed = one lap, open = from here to the end
    this.perLap = m.perLap;
    this.shape = trace(m.perLap ? this.path.slice(0, m.perLap).map((w) => w.p) : [this.from, ...this.path.map((w) => w.p)], !!m.perLap);
    this.gapLen = R * rand(.3, .42);
    this.s = 0;
  }

  nextMood() {
    // weighted draw, never the same twice in a row (pentacle: weight .3, the rest 1)
    const others = MOOD_KEYS.filter((k) => k !== this.moodKey);
    let r = Math.random() * others.reduce((s, k) => s + (MOODS[k].weight ?? 1), 0);
    this.setMood(others.find((k) => (r -= MOODS[k].weight ?? 1) < 0) ?? others[0]);
  }

  moodTarget(dt) {
    let s = this.path[this.seg];
    this.segT += dt;
    while (this.segT >= s.dur + s.pause) {
      this.segT -= s.dur + s.pause;
      this.from = s.p;
      if (++this.seg >= this.path.length) {
        // too short for a mood (fast tempo): a closed shape laps on, an open one is drawn again
        if (this.t - this.moodSince < MOOD_MIN && this.perLap && this.path.length > this.perLap) this.seg = this.perLap;
        else { if (this.t - this.moodSince < MOOD_MIN) this.setMood(this.moodKey); else this.nextMood(); this.segT = 0; s = this.path[0]; break; }
      }
      s = this.path[this.seg];
    }
    const u = Math.min(1, this.segT / s.dur);
    const e = s.ease === 'linear' ? u : smooth(u);
    // where the leader is on the trace, in arc length
    const sh = this.shape, j = this.perLap ? (this.seg - 1) % this.perLap : this.seg;
    this.s = j < 0 ? 0 : sh.cum[j] + e * (sh.cum[j + 1] - sh.cum[j]);
    this.blend = this.seg === 0 ? e : 1;
    return [lerp(this.from[0], s.p[0], e), lerp(this.from[1], s.p[1], e)];
  }

  scheduleNext(delay) {
    this.nextEvent = this.t + (delay ?? Math.max(.8, expo(MOODS[this.moodKey].flinchy ? 1.8 : 2.6)));
  }

  // how strong: density ∝ x^-2 on [PMIN, 1], so the closer to full panic, the rarer
  // (with PMIN = .15: 53 % above .25, 9.5 % above .65, 2 % above .9)
  static peak() {
    const PMIN = .15;
    return 1 / (1 / PMIN - Math.random() * (1 / PMIN - 1));
  }

  event(peak = PanicDot.peak()) {
    const now = this.t, big = peak > .6;
    this.peak = peak;
    this.eventEnd = now + lerp(.12, 1.6, Math.pow(peak, 1.3)) * rand(.8, 1.2);   // bigger lasts longer
    this.rise = lerp(15, 9, peak);
    this.after = big && Math.random() < .55 ? 'switch' : 'resume';
    if (big && this.want > 1 && Math.random() < .3) this.want--;   // one gets lost in the panic
    this.scheduleNext(big && Math.random() < .25 ? (this.eventEnd - now) + rand(.4, 1.1) : undefined);   // aftershock
    this.nextPanicTarget = 0;
  }

  soothe() { this.peak = 0; this.eventEnd = 0; this.panic = Math.min(this.panic, .25); this.scheduleNext(rand(5, 8)); }

  step(dt) {
    const t = (this.t += dt);
    if (!reduced && t >= this.nextEvent && t > this.eventEnd) this.event();

    const inEvent = t < this.eventEnd;
    if (!inEvent && this.after) {               // the event just ended
      if (this.after === 'switch' && this.panic > .5 && t - this.moodSince >= MOOD_MIN) this.nextMood();
      this.after = null;
    }
    const goal = inEvent ? this.peak : 0;
    this.panic += (goal - this.panic) * (1 - Math.exp(-(goal > this.panic ? this.rise : 1.3) * dt));
    const P = reduced ? 0 : this.panic;

    // the tempo drifts towards a goal drawn now and then
    if (t >= this.nextTempo) { this.tempoGoal = rand(TEMPO[0], TEMPO[1]); this.nextTempo = t + rand(2, 6); }
    this.tempo += (this.tempoGoal - this.tempo) * (1 - Math.exp(-.7 * dt));
    // the mood keeps going, slower the more it panics
    const mt = this.moodTarget(dt * (reduced ? .5 : this.tempo * (1 - .85 * Math.min(1, P * 1.4))));

    if (t >= this.nextPanicTarget) {
      const rr = R * (0.25 + 0.85 * P) * Math.sqrt(Math.random()), a = rand(0, Math.PI * 2);
      this.panicTarget = [this.p[0] * .3 + rr * Math.cos(a), this.p[1] * .3 + rr * Math.sin(a)];
      this.nextPanicTarget = t + lerp(.5, .07, P) * rand(.6, 1.4);
    }
    const w = Math.pow(Math.min(1, P * 1.25), .8);
    // the panic is one shared shove (offset + jitter + stiffness) applied to every dot alike
    this.D = [w * (this.panicTarget[0] - mt[0]), w * (this.panicTarget[1] - mt[1])];
    this.J = [0, 0];
    if (P > .05) { const j = 5000 * P * P, a = rand(0, Math.PI * 2); this.J = [j * Math.cos(a), j * Math.sin(a)]; }
    this.k = lerp(45, 140, P); this.c = lerp(10.5, 7, P);

    const p = this.p, v = this.v;
    const ax = this.k * (mt[0] + this.D[0] - p[0]) - this.c * v[0] + this.J[0];
    const ay = this.k * (mt[1] + this.D[1] - p[1]) - this.c * v[1] + this.J[1];
    v[0] += ax * dt; v[1] += ay * dt;
    p[0] += v[0] * dt; p[1] += v[1] * dt;

    if (this.collide(p, v, 1)) this.nextPanicTarget = Math.min(this.nextPanicTarget, t + .05);

    this.stepFollowers(dt, P);
    for (const f of this.flashes) if (f.t > 0) f.t = Math.max(0, f.t - dt * 2.2);
  }

  // invisible wall: 60 % bounce, a flash where it hits hard
  collide(p, v, gain) {
    const lim = R - DOT, dist = Math.hypot(p[0], p[1]);
    if (dist <= lim) return false;
    const nx = p[0] / dist, ny = p[1] / dist;
    p[0] = nx * lim; p[1] = ny * lim;
    const vn = v[0] * nx + v[1] * ny;
    if (vn <= 0) return false;
    v[0] -= 1.6 * vn * nx; v[1] -= 1.6 * vn * ny;
    if (vn > 45) this.flash(Math.atan2(ny, nx), Math.min(1, vn / 160) * gain);
    return true;
  }

  // ---- companions: 0 to 5 more dots on the same trace, as far apart as they can be
  spawn() {
    const g = el('g', { opacity: .85 });
    this.svg.insertBefore(g, this.halo);
    const a = el('ellipse', { class: 'calm', rx: DOT, ry: DOT }, g);
    const h = el('ellipse', { class: 'hot', rx: DOT, ry: DOT, opacity: 0 }, g);
    // born out of the leader, then falls behind
    this.followers.push({ g, a, h, p: [this.p[0], this.p[1]], v: [this.v[0] * .3, this.v[1] * .3], off: 0, km: rand(.85, 1.15), s: 0, out: false });
  }

  stepFollowers(dt, P) {
    const t = this.t;
    const calmLeg = this.seg === 0;   // during a transition: no spawn, no count change
    if (!calmLeg && this.pendingWant) { this.want = this.pendingWant; this.pendingWant = 0; }
    if (!reduced && !calmLeg && t >= this.nextCount) {
      this.want = drawCount();   // a fresh draw, so the time shares stay those of COUNT_W
      this.nextCount = t + Math.max(2, expo(6));
    }
    const alive = this.followers.filter((f) => !f.out);
    if (!calmLeg && t >= this.nextSpawn && alive.length !== this.want - 1) {
      if (alive.length < this.want - 1) this.spawn();
      else alive[alive.length - 1].out = true;
      this.nextSpawn = t + rand(.25, .6);
    }
    const n = this.followers.filter((f) => !f.out).length + 1;
    let i = 0;
    for (const f of this.followers) {
      if (!f.out) {
        // closed trace: dot i of n sits i/n of the lap's length behind the leader; open: a fixed gap.
        // f.off eases to its goal, so a dot slides along the trace to its new place
        i++;
        const goal = this.shape.closed ? i * this.shape.L / n : i * this.gapLen * Math.min(1, 3 / (n - 1));
        f.off += (goal - f.off) * (1 - Math.exp(-2.5 * dt));
      }
      let q = along(this.shape, this.s - f.off);
      if (f.q0 && this.blend < 1) q = [lerp(f.q0[0], q[0], this.blend), lerp(f.q0[1], q[1], this.blend)];
      f.lastQ = q;
      const k = this.k * f.km, c = this.c, p = f.p, v = f.v;
      const ax = k * (q[0] + this.D[0] - p[0]) - c * v[0] + this.J[0];
      const ay = k * (q[1] + this.D[1] - p[1]) - c * v[1] + this.J[1];
      v[0] += ax * dt; v[1] += ay * dt;
      p[0] += v[0] * dt; p[1] += v[1] * dt;
      this.collide(p, v, .6);
      f.s = f.out ? f.s - dt / .3 : Math.min(1, f.s + dt / .4);
    }
    this.followers = this.followers.filter((f) => (f.out && f.s <= 0 ? (f.g.remove(), false) : true));
  }

  record() {
    this.hist.unshift([this.p[0], this.p[1]]);
    if (this.hist.length > INK) this.hist.length = INK;
  }

  flash(angle, strength) {
    const f = this.flashes[this.flashI++ % this.flashes.length];
    const span = .25 + .35 * strength, rr = R + 1.5, a0 = angle - span, a1 = angle + span;
    f.e.setAttribute('d', `M${rr * Math.cos(a0)} ${rr * Math.sin(a0)}A${rr} ${rr} 0 0 1 ${rr * Math.cos(a1)} ${rr * Math.sin(a1)}`);
    f.t = .4 + .6 * strength;
  }

  render() {
    const [x, y] = this.p, [vx, vy] = this.v, P = this.panic, speed = Math.hypot(vx, vy);
    const s = 1 + Math.min(speed / 260, .75);
    this.g.setAttribute('transform', `translate(${x} ${y}) rotate(${Math.atan2(vy, vx) * 180 / Math.PI})`);
    for (const e of this.dots) { e.setAttribute('rx', DOT * s); e.setAttribute('ry', DOT / Math.sqrt(s)); }
    this.hot.setAttribute('opacity', Math.min(1, P * 1.2).toFixed(3));
    this.halo.setAttribute('cx', x); this.halo.setAttribute('cy', y);
    this.halo.setAttribute('r', DOT * (2 + 1.6 * P));
    this.halo.setAttribute('opacity', (.1 + .12 * P).toFixed(3));
    this.trail.forEach((c, i) => {
      const h = this.hist[i * 2 + 1];
      if (!h) return;
      c.setAttribute('cx', h[0]); c.setAttribute('cy', h[1]);
      c.setAttribute('opacity', ((1 - i / TRAIL) * .35 * Math.min(1, speed / 70)).toFixed(3));
    });
    const third = INK / 3;
    this.ink.forEach((pl, i) => {
      const part = this.hist.slice(i * third, (i + 1) * third + 1);
      pl.setAttribute('points', part.map((h) => h[0].toFixed(1) + ',' + h[1].toFixed(1)).join(' '));
    });
    for (const f of this.flashes) f.e.setAttribute('opacity', f.t.toFixed(3));
    const hot = Math.min(1, P * 1.2).toFixed(3);
    for (const f of this.followers) {
      const u = f.s - 1, sc = f.out ? Math.max(0, f.s) : 1 + 2.7 * u * u * u + 1.7 * u * u;   // pop in, shrink out
      const fs = 1 + Math.min(Math.hypot(f.v[0], f.v[1]) / 260, .75);
      f.g.setAttribute('transform', `translate(${f.p[0]} ${f.p[1]}) rotate(${Math.atan2(f.v[1], f.v[0]) * 180 / Math.PI}) scale(${(.8 * sc).toFixed(3)})`);
      for (const e of [f.a, f.h]) { e.setAttribute('rx', DOT * fs); e.setAttribute('ry', DOT / Math.sqrt(fs)); }
      f.h.setAttribute('opacity', hot);
    }
  }
}

// one requestAnimationFrame loop for every mounted dot, paused while the tab is hidden
const live = new Set()
let raf = 0, last = 0
const frame = (now) => {
  const dt = Math.min((now - last) / 1000 || 0, 1 / 30)
  last = now
  const n = Math.max(1, Math.ceil(dt / (1 / 120)))   // substeps keep the stiff spring stable
  for (const d of live) { for (let i = 0; i < n; i++) d.step(dt / n); d.record(); d.render() }
  raf = live.size && !document.hidden ? requestAnimationFrame(frame) : 0
}
const kick = () => { if (!raf && live.size && !document.hidden) raf = requestAnimationFrame((t) => { last = t; frame(t) }) }
if (typeof document !== 'undefined') document.addEventListener('visibilitychange', kick)

// draw a dot into an empty <svg viewBox="-50 -50 100 100">; returns the function that removes it
export function mount(svg, opts) {
  const d = new PanicDot(svg, opts)
  live.add(d)
  kick()
  return () => { live.delete(d); svg.replaceChildren() }
}
