"use strict";
// All text goes in with textContent, never innerHTML.
const $ = (s, el = document) => el.querySelector(s);
const SVG = "http://www.w3.org/2000/svg";

function h(tag, attrs = {}, ...kids) {
  const el = tag.startsWith("svg:") ? document.createElementNS(SVG, tag.slice(4)) : document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) {
    if (v === undefined || v === null || v === false) continue;
    if (k.startsWith("on")) el.addEventListener(k.slice(2), v);
    else el.setAttribute(k, v === true ? "" : v);
  }
  el.append(...kids.flat(Infinity).filter((c) => c !== null && c !== undefined && c !== false).map((c) => (c instanceof Node ? c : document.createTextNode(String(c)))));
  return el;
}

async function api(path, body) {
  const res = await fetch(`/admin/api/${path}`, body ? { method: "POST", headers: { "content-type": "application/json", "x-breezy": "1" }, body: JSON.stringify(body) } : {});
  const data = await res.json().catch(() => ({}));
  if (res.status === 401 && path !== "login") { showLogin(); throw new Error("signed out"); }
  if (!res.ok) throw new Error(data.error || `error ${res.status}`);
  return data;
}

let toastTimer;
function toast(text) {
  const t = $("#toast");
  t.textContent = text;
  t.classList.add("show");
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => t.classList.remove("show"), 2400);
}
const act = async (fn, done = "Saved") => { try { await fn(); toast(done); } catch (e) { toast(e.message); } };

// ---- formatting ----
const usd = (micro, d = 2) => `$${(micro / 1e6).toFixed(d)}`;
const small = (micro) => (micro === 0 ? "$0" : micro < 10_000 ? "<$0.01" : usd(micro));
const num = (n) => (n >= 1e6 ? `${(n / 1e6).toFixed(1)}M` : n >= 1e3 ? `${(n / 1e3).toFixed(1)}k` : String(Math.round(n)));
const secs = (ms) => (ms < 10_000 ? `${(ms / 1000).toFixed(1)} s` : `${Math.round(ms / 1000)} s`);
const clock = (ms) => new Date(ms).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
const when = (ms) => new Date(ms).toLocaleString([], { month: "short", day: "numeric", hour: "2-digit", minute: "2-digit" });
const day = (iso) => new Date(`${iso}T00:00:00Z`).toLocaleDateString([], { month: "short", day: "numeric", timeZone: "UTC" });
const plural = (n, one, many = `${one}s`) => `${n} ${n === 1 ? one : many}`;
const span = (s) => (s < 3600 ? `${Math.max(1, Math.round(s / 60))} min` : s < 172_800 ? `${Math.round(s / 3600)} h` : `${Math.round(s / 86_400)} days`);
const toolName = (t) => t.replaceAll("_", " ");
const series = (model = "") => (model.includes("image") ? "image" : model.includes("sol") ? "main" : model.includes("terra") ? "quick" : "other");
const SERIES = { main: "Main model", quick: "Quick model", image: "Images", other: "Other" };

// ---- tooltip ----
function tip(el, title, lines) {
  const show = (x, y) => {
    const box = $("#tip");
    box.replaceChildren(h("b", {}, title), ...lines.filter(Boolean).map((l) => h("div", {}, l)));
    box.hidden = false;
    const r = box.getBoundingClientRect();
    box.style.left = `${Math.max(8, Math.min(innerWidth - r.width - 8, x + 12))}px`;
    box.style.top = `${y - r.height - 12 < 8 ? y + 16 : y - r.height - 12}px`;
  };
  const hide = () => { $("#tip").hidden = true; };
  el.addEventListener("pointermove", (e) => show(e.clientX, e.clientY));
  el.addEventListener("pointerleave", hide);
  el.addEventListener("focus", () => { const r = el.getBoundingClientRect(); show(r.x + r.width / 2, r.y); });
  el.addEventListener("blur", hide);
  return el;
}

// Draws at the real width, and again when the width changes.
let observers = [];
function plot(height, label, draw) {
  const svg = h("svg:svg", { height, role: "group", "aria-label": label });
  const box = h("div", { class: "plot" }, svg);
  let last = 0;
  const watch = new ResizeObserver(() => {
    const width = Math.round(box.clientWidth);
    if (width < 120 || width === last) return;
    const first = !last;
    last = width;
    svg.setAttribute("viewBox", `0 0 ${width} ${height}`);
    svg.replaceChildren(...draw(width, first));
  });
  watch.observe(box);
  observers.push(watch);
  return box;
}

const legend = (keys) => h("div", { class: "legend" }, keys.map(([cls, label]) => h("span", {}, h("i", { class: `key ${cls}` }), label)));

// The last 24 hours: one streak per answer. Right end is when, height is how
// long it took, tail length is what it cost.
function airChart(turns, now, names) {
  const H = 210, P = { l: 40, r: 8, t: 10, b: 22 };
  const top = Math.max(16_000, ...turns.map((t) => t.ms)) * 1.25, floor = 500;
  const maxCost = Math.max(1, ...turns.map((t) => t.cost));
  return plot(H, "Answers in the last 24 hours, by time and how long each took", (W, first) => {
    const x = (at) => P.l + ((at - (now - 86_400_000)) / 86_400_000) * (W - P.l - P.r);
    const y = (ms) => H - P.b - (Math.log(Math.max(floor, ms) / floor) / Math.log(top / floor)) * (H - P.t - P.b);
    const out = [];
    for (const ms of [1000, 4000, 16_000, 64_000].filter((v) => v < top)) {
      out.push(h("svg:line", { class: "grid-line", x1: P.l, x2: W - P.r, y1: y(ms), y2: y(ms) }), h("svg:text", { x: 0, y: y(ms) + 4 }, `${ms / 1000} s`));
    }
    const step = W < 560 ? 8 : 4;
    // Ticks on round hours, clear of the "now" label.
    for (let at = Math.ceil((now - 86_400_000) / 3_600_000) * 3_600_000; at < now; at += 3_600_000) {
      if (new Date(at).getHours() % step === 0 && x(at) < W - P.r - 70) out.push(h("svg:text", { x: x(at), y: H - 4, "text-anchor": "middle" }, clock(at)));
    }
    out.push(h("svg:text", { x: W - P.r, y: H - 4, "text-anchor": "end" }, "now"));
    for (const t of [...turns].reverse()) {
      const cx = x(t.at), cy = y(t.ms), len = 10 + 54 * Math.sqrt(t.cost / maxCost);
      const failed = !["ok", "stopped", "steered"].includes(t.status);
      const cls = failed ? "s-fail" : `s-${series(t.model)}`;
      const g = h("svg:g", { tabindex: 0, class: first ? "streak-in" : undefined, "aria-label": `${clock(t.at)}, ${names[t.user] ?? t.user}, ${secs(t.ms)}, ${failed ? "failed" : SERIES[series(t.model)]}` },
        h("svg:path", { class: `${cls} tail`, d: `M${Math.max(P.l, cx - len)},${cy} L${cx},${cy - 3.5} L${cx},${cy + 3.5} Z` }),
        failed ? h("svg:path", { class: cls, d: `M${cx - 5},${cy - 3}l3-2 2 3 2-3 3 2-3 3 3 3-3 2-2-3-2 3-3-2 3-3z` }) : h("svg:circle", { class: cls, cx, cy, r: 4 }),
        h("svg:circle", { class: "mark-hit", cx, cy, r: 11 }));
      if (first) g.style.animationDelay = `${Math.round(Math.max(0, (cx - P.l) / W) * 500)}ms`;
      out.push(tip(g, `${names[t.user] ?? t.user} in ${names[t.channel] ?? t.channel}`, [
        `${clock(t.at)}, answered in ${secs(t.ms)}, ${small(t.cost)}`,
        `${SERIES[series(t.model)]}, ${plural(t.steps, "step")}${failed ? `, ${t.status}` : ""}`,
        t.tools.length ? `Used ${t.tools.map(toolName).join(", ")}` : "No tools",
      ]));
    }
    if (!turns.length) out.push(h("svg:text", { x: W / 2, y: H / 2, "text-anchor": "middle" }, "Quiet so far. Send Breezy a message and it shows up here."));
    return out;
  });
}

// Spend per day, stacked by model.
function spendChart(days) {
  const H = 190, P = { l: 44, r: 4, t: 10, b: 22 };
  const split = days.map((d) => {
    const parts = { main: 0, quick: 0, image: 0, other: 0 };
    for (const [model, cost] of Object.entries(d.byModel)) parts[series(model)] += cost;
    return parts;
  });
  const max = Math.max(20_000, ...days.map((d) => d.cost)) * 1.1;
  return plot(H, "Spend per day for the last 14 days", (W) => {
    const slot = (W - P.l - P.r) / days.length, bw = Math.min(28, slot * 0.64);
    const y = (v) => H - P.b - (v / max) * (H - P.t - P.b);
    const out = [0, 0.5, 1].flatMap((f) => [
      h("svg:line", { class: "grid-line", x1: P.l, x2: W - P.r, y1: y(max * f), y2: y(max * f) }),
      h("svg:text", { x: 0, y: y(max * f) + 4 }, usd(max * f, max < 1e6 ? 2 : 1)),
    ]);
    days.forEach((d, i) => {
      const bx = P.l + i * slot + (slot - bw) / 2;
      const g = h("svg:g", { tabindex: 0, "aria-label": `${day(d.date)}: ${usd(d.cost, 3)}` });
      let base = H - P.b;
      const stack = Object.entries(split[i]).filter(([, v]) => v > 0);
      stack.forEach(([key, v], n) => {
        const height = Math.max(1.5, H - P.b - y(v)), last = n === stack.length - 1;
        const r = last ? Math.min(4, height) : 0, gap = last ? 0 : Math.min(2, height - 1);
        base -= height;
        g.append(h("svg:path", { class: `s-${key}`, d: `M${bx},${base + height} V${base + gap + r} q0,${-r} ${r},${-r} H${bx + bw - r} q${r},0 ${r},${r} V${base + height} Z` }));
      });
      g.append(h("svg:rect", { class: "mark-hit", x: P.l + i * slot, y: P.t, width: slot, height: H - P.t - P.b }));
      out.push(tip(g, `${day(d.date)}: ${usd(d.cost, 3)}`, [
        ...stack.map(([key, v]) => `${SERIES[key]} ${usd(v, 3)}`),
        `${plural(d.calls, "model call")}${d.errors ? `, ${d.errors} failed` : ""}`,
        d.input ? `${Math.round((d.cached / d.input) * 100)}% of input was cached` : "",
      ]));
    });
    out.push(h("svg:text", { x: P.l, y: H - 4 }, day(days[0].date)), h("svg:text", { x: W - P.r, y: H - 4, "text-anchor": "end" }, "today"));
    return out;
  });
}

function memoryChart(samples, limit) {
  const H = 160, P = { l: 52, r: 4, t: 10, b: 22 };
  const max = Math.max(limit * 1.1, ...samples.map((s) => s.rss * 1.1));
  const mib = (v) => Math.round(v > 10_000 ? v / 1048576 : v);
  return plot(H, "Process memory over the last two days", (W) => {
    const from = samples[0].at, to = Math.max(from + 1, samples[samples.length - 1].at);
    const x = (at) => P.l + ((at - from) / (to - from)) * (W - P.l - P.r);
    const y = (v) => H - P.b - (v / max) * (H - P.t - P.b);
    const out = [0, limit / 2].flatMap((v) => [h("svg:line", { class: "grid-line", x1: P.l, x2: W - P.r, y1: y(v), y2: y(v) }), h("svg:text", { x: 0, y: y(v) + 4 }, `${v} MiB`)]);
    out.push(h("svg:line", { class: "mem-limit", x1: P.l, x2: W - P.r, y1: y(limit), y2: y(limit) }), h("svg:text", { x: 0, y: y(limit) + 4 }, `${limit} MiB`),
      h("svg:text", { x: W - P.r, y: y(limit) - 6, "text-anchor": "end" }, "limit on Nest"));
    out.push(h("svg:path", { class: "mem-line", d: samples.map((s, i) => `${i ? "L" : "M"}${x(s.at)},${y(mib(s.rss))}`).join(" ") }));
    samples.forEach((s, i) => {
      const g = h("svg:g", {}, h("svg:rect", { class: "mark-hit", x: x(s.at) - (W / samples.length) / 2, y: P.t, width: Math.max(2, W / samples.length), height: H - P.t - P.b }));
      out.push(tip(g, `${mib(s.rss)} MiB`, [when(s.at)]));
    });
    out.push(h("svg:text", { x: P.l, y: H - 4 }, when(from)), h("svg:text", { x: W - P.r, y: H - 4, "text-anchor": "end" }, when(to)));
    return out;
  });
}

function bars(rows, empty) {
  if (!rows.length) return h("p", { class: "empty" }, empty);
  const max = Math.max(1, ...rows.map((r) => r.value));
  return h("div", { class: "bars" }, rows.map((r) => {
    const fill = h("b");
    fill.style.width = `${(r.value / max) * 100}%`;
    return h("div", { class: "bar" }, h("span", { title: r.name }, r.name), h("span", { class: "line" }, fill), h("span", {}, r.note));
  }));
}

function heatmap(heat) {
  const days = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
  const max = Math.max(1, ...heat.flat());
  return h("div", { class: "heat" }, heat.map((row, d) => [h("span", {}, days[d]), row.map((n, hour) => {
    const cell = h("i", { class: n ? `l${Math.min(4, Math.ceil((n / max) * 4))}` : undefined });
    return tip(cell, `${days[d]} ${String(hour).padStart(2, "0")}:00`, [plural(n, "message")]);
  })]), h("span"), [0, 6, 12, 18].map((hour) => h("span", { class: "hour" }, `${String(hour).padStart(2, "0")}:00`)));
}

// ---- shared pieces ----
const pageHead = (title, sub, ...controls) => h("div", { class: "page-head" }, h("div", {}, h("h1", {}, title), sub && h("p", {}, sub)), h("div", { class: "tools" }, controls));
const block = (title, body, extra, cls = "panel") => h("section", { class: "block" }, h("header", {}, h("h2", {}, title), extra), h("div", { class: cls }, body));
const empty = (text) => h("p", { class: "empty" }, text);
const table = (cols, rows) => h("div", { class: "table-wrap" }, h("table", {},
  h("thead", {}, h("tr", {}, cols.map(([label, cls]) => h("th", { class: cls, scope: "col" }, label)))),
  h("tbody", {}, rows.map((cells) => h("tr", {}, cells.map((c, i) => h("td", { class: cols[i][1] }, c)))))));
const line = (title, sub, ...actions) => h("div", { class: "row" }, h("div", { class: "grow" }, title, sub && h("small", {}, sub)), actions.length ? h("div", { class: "actions" }, actions) : null);
const tag = (text, cls = "") => h("span", { class: `tag ${cls}` }, text);
function toggle(on, label, change) {
  const b = h("button", { class: "toggle", type: "button", role: "switch", "aria-checked": String(on), "aria-label": label });
  b.addEventListener("click", async () => {
    const next = b.getAttribute("aria-checked") !== "true";
    b.setAttribute("aria-checked", String(next));
    try { await change(next); toast("Saved"); } catch (e) { b.setAttribute("aria-checked", String(!next)); toast(e.message); }
  });
  return b;
}
function moneyInput(label, value, save) {
  const input = h("input", { class: "money", type: "number", min: 0, step: "0.25", value: (value / 1e6).toFixed(2), "aria-label": label });
  input.addEventListener("change", () => act(() => save(Math.round(Number(input.value) * 1e6))));
  return input;
}
const named = (names, id) => names[id] ?? (id || "unknown");
const RESULT = { ok: ["Answered", "good"], stopped: ["Stopped", ""], steered: ["Redirected", ""], budget: ["Out of budget", "warn"], error: ["Failed", "bad"] };
const result = (status) => tag(...(RESULT[status] ?? [status, "warn"]));

function setLive(paused) {
  $("#live").classList.toggle("paused", paused);
  $("#live").lastElementChild.textContent = paused ? "Paused" : "Answering";
}

// ---- pages ----
const views = {
  overview: ["Overview", async (reload) => {
    const d = await api("overview");
    setLive(d.health.paused);
    const n = d.speed.answersToday;
    const headline = d.health.paused ? "Breezy is paused. Only you get answers."
      : n ? `Breezy answered ${plural(n, "message")} today${d.speed.p50 ? `, usually in ${secs(d.speed.p50)}` : ""}.`
        : "No messages for Breezy yet today.";
    const lede = `Running for ${span(d.health.uptime)} on ${d.health.rssMiB} MiB of 256. ${d.health.failures ? `${plural(d.health.failures, "answer")} failed in the last day.` : "Nothing failed in the last day."}`;

    const b = d.budget;
    const pct = (v) => `${Math.min(100, (v / b.limit) * 100)}%`;
    const fill = h("b", { class: "fill" }), reserve = h("b", { class: "reserve" }), pace = h("b", { class: "pace" });
    fill.style.width = pct(b.spent);
    reserve.style.width = pct(Math.max(0, b.limit - b.spendable));
    pace.style.left = pct(d.projection);
    // A forecast from one or two days of spending says nothing.
    const early = d.monthDay < 3;
    const over = !early && d.projection > b.spendable;
    const forecast = early ? "Too early in the month to forecast" : over ? `At this pace it runs out before the month ends (${usd(d.projection)})` : `On pace for ${usd(d.projection)} by month end`;
    const gauge = h("div", { class: "gauge" },
      h("div", { class: "words" }, h("strong", {}, `${usd(b.spent)} spent of ${usd(b.limit)} this month`), h("span", { class: over ? "error" : "muted" }, forecast)),
      tip(h("div", { class: "track", tabindex: 0, role: "img", "aria-label": `${usd(b.spent)} spent of ${usd(b.limit)}. ${forecast}` }, fill, reserve, !early && b.spent > 0 && pace),
        `${usd(b.left)} left to spend`, [early ? "" : "The dark mark is the month-end forecast", `The striped end is kept back: ${usd(b.limit - b.spendable)}`, `${b.images} of ${b.imageLimit} images used`]));

    const latest = d.wind.slice(0, 6);
    const recent = latest.length ? h("div", { class: "rows" }, latest.map((t) => line(
      `${named(d.names, t.user)} in ${named(d.names, t.channel)}`,
      `${clock(t.at)}, ${secs(t.ms)}, ${t.tools.length ? t.tools.map(toolName).join(", ") : "no tools"}`,
      result(t.status)))) : empty("No answers in the last day.");

    return [h("div", { class: "stack" },
      h("div", { class: "sky" },
        h("div", {}, h("h1", {}, headline), h("p", { class: "lede" }, lede)),
        h("div", { class: "block" }, airChart(d.wind, d.now, d.names),
          legend([["main", "Main model"], ["quick", "Quick model"], ["fail", "Failed"]]),
          h("p", { class: "muted" }, "Each streak is one answer. Higher took longer, a longer tail cost more.")),
        gauge),
      h("div", { class: "split" },
        block("Spend per day", [spendChart(d.days), legend([["main", "Main model"], ["quick", "Quick model"], ["image", "Images"], ["", "Other"]])], h("span", { class: "muted" }, "14 days")),
        block("Latest answers", recent, h("a", { href: "#conversations" }, "See all"))),
      h("div", { class: "split" },
        block("When people ask", heatmap(d.heat), h("span", { class: "muted" }, "Last 4 weeks, Dubai time")),
        block("Coming up", d.upcoming.length ? h("div", { class: "rows" }, d.upcoming.map((s) => line(s.prompt ?? `A ${s.kind} of someone else's`, when(s.next)))) : empty("Nothing scheduled. Ask Breezy to remind you of something."), h("a", { href: "#work" }, "Manage"))),
      h("div", { class: "halves" },
        block("Most used tools", bars(d.tools.map(([name, count]) => ({ name: toolName(name), value: count, note: String(count) })), "No tools used in the last two weeks."), h("span", { class: "muted" }, "14 days")),
        block("Who asks most", bars(d.people.map((p) => ({ name: named(d.names, p.user), value: p.turns, note: `${p.turns}, ${small(p.cost ?? 0)}` })), "Nobody has asked anything yet."),
          h("span", { class: "muted" }, d.ratings.up + d.ratings.down ? `30 days. Ratings: ${d.ratings.up} good, ${d.ratings.down} bad` : "30 days"))))];
  }],

  conversations: ["Conversations", async () => {
    const d = await api("turns");
    const holder = h("div", { class: "panel flush" });
    const people = [...new Set(d.turns.map((t) => t.user))];
    const who = h("select", { "aria-label": "Person" }, h("option", { value: "" }, "Everyone"), people.map((u) => h("option", { value: u }, named(d.names, u))));
    const failed = h("input", { type: "checkbox" });
    const find = h("input", { type: "search", placeholder: "Filter by tool or channel", "aria-label": "Filter by tool or channel" });
    const draw = () => {
      const q = find.value.trim().toLowerCase();
      const rows = d.turns.filter((t) => (!who.value || t.user === who.value) && (!failed.checked || !["ok", "stopped", "steered"].includes(t.status))
        && (!q || `${named(d.names, t.channel)} ${t.tools.map(toolName).join(" ")}`.toLowerCase().includes(q)));
      holder.replaceChildren(rows.length ? table(
        [["When", "tight"], ["Who", ""], ["Where", ""], ["Tools used", ""], ["Model", "tight"], ["Steps", "num"], ["Tokens", "num"], ["Took", "num"], ["Cost", "num"], ["Result", "tight"]],
        rows.map((t) => [when(t.at), named(d.names, t.user), named(d.names, t.channel), t.tools.map(toolName).join(", ") || h("span", { class: "muted" }, "none"), SERIES[series(t.model)].replace(" model", ""), t.steps, t.calls ? h("details", {}, h("summary", {}, num(t.input+t.output)), h("div", {}, num(t.input)+" in · "+num(t.output)+" out"),h("div", {},num(t.cached)+" cached · "+small(t.savings)+" saved vs write rate"),h("div",{},t.calls+" calls · "+t.web+" searches")) : "–", secs(t.ms), small(t.cost), [result(t.status), t.vote && [" ", tag(t.vote === "up" ? "Rated good" : "Rated bad", t.vote === "up" ? "good" : "bad")]]]),
      ) : empty(d.turns.length ? "No answers match these filters." : "No answers in the last 30 days."));
    };
    who.addEventListener("change", draw);
    failed.addEventListener("change", draw);
    find.addEventListener("input", draw);
    draw();
    return [pageHead("Conversations", "Every answer from the last 30 days: who asked, what Breezy used, how long it took. Message text is never stored here.", who, h("label", {}, failed, " Only failures"), find), holder];
  }],

  people: ["People", async (reload) => {
    const d = await api("people");
    const post = async (body) => { await api("controls", body); await reload(); };
    const rows = d.people.map((p) => {
      const fill = h("b");
      fill.style.width = `${Math.min(100, p.limit ? (p.spent / p.limit) * 100 : 100)}%`;
      const length = h("select", { "aria-label": `Ban length for ${named(d.names, p.user)}` }, [["1h", "1 hour"], ["1d", "1 day"], ["7d", "1 week"], ["perm", "For good"]].map(([v, l]) => h("option", { value: v }, l)));
      return [
        [named(d.names, p.user), p.owner && [" ", tag("You")], p.banned && [" ", tag("Banned", "bad")], p.status !== "allowed" && [" ", tag("Said no", "warn")]],
        p.last ? when(p.last) : h("span", { class: "muted" }, "never"), p.turns,
        [h("div", {}, `${small(p.spent)} of`, " ", moneyInput(`Monthly limit for ${named(d.names, p.user)}`, p.limit, (limit) => api("controls", { scope: `user:${p.user}`, limit }))), h("div", { class: "meter" }, fill)],
        p.memories, p.schedules, p.github || p.servers ? [p.github && tag("GitHub"), " ", p.servers ? tag(plural(p.servers, "MCP server")) : null] : h("span", { class: "muted" }, "nothing"),
        p.owner ? "" : p.banned ? h("button", { onclick: () => act(() => post({ unban: p.user }), "Unbanned") }, "Unban")
          : h("div", { class: "tools" }, length, h("button", { class: "danger", onclick: () => act(() => post({ ban: p.user, length: length.value }), "Banned") }, "Ban")),
      ];
    });
    return [pageHead("People", "Everyone who has opted in or out. Their memories and messages stay private."),
      h("div", { class: "panel flush" }, rows.length ? table([["Person", ""], ["Last asked", "tight"], ["Answers, 30 days", "num"], ["Spend this month", "tight"], ["Memories", "num"], ["Scheduled", "num"], ["Connected", ""], ["Access", "tight"]], rows) : empty("Nobody has opted in yet."))];
  }],

  memory: ["Memory", async () => {
    const holder = h("div", { class: "panel flush" });
    const kinds = h("select", { "aria-label": "Kind" });
    const note = h("p", { class: "muted" });
    let facts = [];
    const draw = () => {
      const rows = facts.filter((f) => !kinds.value || (kinds.value === "replaced" ? f.status !== "active" : f.status === "active" && f.kind === kinds.value));
      holder.replaceChildren(rows.length ? h("div", { class: "rows" }, rows.map(row)) : empty(facts.length ? "Nothing of that kind." : "Nothing remembered yet. Tell Breezy something about yourself, or add it above."));
    };
    async function load() {
      const d = await api(`memory?q=${encodeURIComponent(find.value)}`);
      facts = d.facts;
      note.textContent = `${plural(d.facts.filter((f) => f.status === "active").length, "memory", "memories")} about you.${d.others.facts ? ` Breezy also holds ${d.others.facts} for ${plural(d.others.users, "other person", "other people")}, which stay private.` : ""}`;
      const keep = kinds.value;
      kinds.replaceChildren(h("option", { value: "" }, "All kinds"), ...[...new Set(d.facts.filter((f) => f.status === "active").map((f) => f.kind))].map((k) => h("option", { value: k }, k)), h("option", { value: "replaced" }, "replaced"));
      kinds.value = keep;
      if (kinds.selectedIndex < 0) kinds.value = "";
      draw();
    }
    function row(f) {
      const el = line(f.body, `${f.subject ? `${f.subject}. ` : ""}${f.scope === "user" ? "About you" : "From a channel"}, ${when(f.updated)}`,
        tag(f.status === "active" ? f.kind : "replaced", f.status === "active" ? "" : "warn"),
        f.status === "active" && h("button", { onclick: () => edit(el, f) }, "Edit"),
        h("button", { class: "danger", onclick: () => act(async () => { await api("memory", { op: "delete", id: f.id }); await load(); }, "Forgotten") }, "Forget"));
      return el;
    }
    function edit(el, f) {
      const area = h("textarea", { rows: 3, "aria-label": "Memory text" });
      area.value = f.body;
      el.replaceChildren(h("div", { class: "grow" }, area), h("div", { class: "actions" },
        h("button", { class: "primary", onclick: () => act(async () => { await api("memory", { op: "edit", id: f.id, body: area.value }); await load(); }) }, "Save"),
        h("button", { onclick: draw }, "Cancel")));
      area.focus();
    }
    let timer;
    const find = h("input", { type: "search", placeholder: "Search memories", "aria-label": "Search memories", oninput: () => { clearTimeout(timer); timer = setTimeout(() => act(load, ""), 200); } });
    kinds.addEventListener("change", draw);
    const add = h("input", { placeholder: "Something to remember, like: keep replies short", maxlength: 400, required: true, "aria-label": "New memory" });
    add.style.flex = "1";
    const form = h("form", { class: "tools", onsubmit: (e) => { e.preventDefault(); act(async () => { await api("memory", { op: "add", body: add.value }); add.value = ""; await load(); }, "Remembered"); } }, add, h("button", { class: "primary", type: "submit" }, "Remember"));
    await load();
    return [pageHead("Memory", null, kinds, find), h("div", { class: "stack" }, form, h("div", { class: "block" }, note, holder))];
  }],

  work: ["Work", async (reload) => {
    const d = await api("work");
    const post = async (type, id, op) => { await api("work", { type, id, op }); await reload(); };
    const button = (type, id, op, label, done, cls) => h("button", { class: cls, onclick: () => act(() => post(type, id, op), done) }, label);
    const schedules = d.schedules.map((s) => {
      const row = line(s.prompt ?? `A ${s.kind} of someone else's (private)`,
        `${named(d.names, s.user)}, ${s.kind}, next ${when(s.next)}${s.failures ? `, ${plural(s.failures, "failure")} in a row` : ""}`,
        s.status !== "active" && tag(s.status, "warn"),
        s.status === "active" ? button("schedule", s.id, "pause", "Pause", "Paused") : button("schedule", s.id, "resume", "Resume", "Resumed"),
        button("schedule", s.id, "cancel", "Cancel", "Cancelled", "danger"));
      if (s.runs.length) row.firstChild.append(h("div", { class: "runs" }, [...s.runs].reverse().map((r) => tip(h("i", { class: r.ok ? undefined : "fail", tabindex: 0, role: "img", "aria-label": `${when(r.at)}: ${r.ok ? "ran" : "failed"}` }), r.ok ? "Ran" : "Failed", [when(r.at), r.note]))));
      return row;
    });
    const jobs = d.jobs.map((j) => {
      const row = line(j.goal ?? "A job of someone else's (private)", `${named(d.names, j.user)}, updated ${when(j.updated)}`,
        tag(j.status, j.status === "done" ? "good" : j.status === "failed" ? "bad" : "warn"),
        j.goal && ["queued","running"].includes(j.status) && button("job",j.id,"pause","Pause","Paused"),
        ["queued", "running","paused"].includes(j.status) && button("job", j.id, "cancel", "Cancel", "Cancelled", "danger"),
        j.goal && ["interrupted", "failed","paused"].includes(j.status) && button("job", j.id, "resume", "Resume", "Queued again"));
      if (j.steps.length) row.firstChild.append(h("details", {}, h("summary", {}, plural(j.steps.length, "step")), h("pre", {}, j.steps.join("\n"))));
      if (j.result) row.firstChild.append(h("details", {}, h("summary", {}, "Result"), h("pre", {}, j.result)));
      return row;
    });
    return [pageHead("Work", "Reminders, recurring posts, watches and background jobs.", h("button", { onclick: () => act(reload, "Refreshed") }, "Refresh")),
      h("div", { class: "stack" },
        d.waiting.length ? block("Waiting for a yes in Slack", h("div", { class: "rows" }, d.waiting.map((w) => line(toolName(w.kind), `${named(d.names, w.user)}, expires ${when(w.expires)}`))), null, "panel") : null,
        h("div", { class: "halves" },
          block("Scheduled", schedules.length ? h("div", { class: "rows" }, schedules) : empty("Nothing scheduled. Try “remind me tomorrow at 9 to water the plants”."), h("span", { class: "muted" }, "Squares are past runs"), "panel flush"),
          block("Background jobs", jobs.length ? h("div", { class: "rows" }, jobs) : empty("No jobs yet. Ask Breezy to research something in the background."), null, "panel flush")))];
  }],

  skills: ["Skills", async (reload) => {
    const d = await api("skills");
    const name = h("input", { required: true, maxlength: 40, pattern: "[a-z0-9\\-]+", placeholder: "weekly-update" });
    const about = h("input", { required: true, maxlength: 160, placeholder: "When the owner asks for the weekly update" });
    const body = h("textarea", { required: true, rows: 12, maxlength: 4000, placeholder: "1. Read #announcements for the last 7 days.\n2. …" });
    const remove = h("button", { class: "danger", type: "button", hidden: true }, "Delete skill");
    const meta = h("p", { class: "muted" });
    const list = h("div", { class: "picks" });
    const open = (s) => {
      name.value = s?.name ?? ""; about.value = s?.about ?? ""; body.value = s?.body ?? "";
      name.readOnly = !!s;
      remove.hidden = !s;
      meta.textContent = s ? `Used ${plural(s.uses, "time")}. Last changed ${when(s.updated)}.` : "Breezy sees the name and the “when” line, and reads the steps only when it needs them.";
      for (const b of list.children) b.setAttribute("aria-pressed", String(b.dataset.name === (s?.name ?? "")));
    };
    list.append(h("button", { type: "button", "data-name": "", onclick: () => open(null) }, "New skill"),
      ...d.skills.map((s) => h("button", { type: "button", "data-name": s.name, onclick: () => open(s) }, s.name)));
    remove.addEventListener("click", () => act(async () => { await api("skills", { op: "delete", name: name.value }); await reload(); }, "Deleted"));
    const form = h("form", { class: "panel form", onsubmit: (e) => { e.preventDefault(); act(async () => { await api("skills", { name: name.value, about: about.value, body: body.value }); await reload(); }); } },
      h("label", {}, "Name", name), h("label", {}, "When to use it", about), h("label", {}, "Steps", body), meta,
      h("div", { class: "tools" }, h("button", { class: "primary", type: "submit" }, "Save skill"), remove));
    open(null);
    return [pageHead("Skills", "Saved ways of doing a task. Breezy picks one up when a request matches."), h("div", { class: "skill-grid" }, list, form),
      d.proposals.length ? block("Patterns from recent answers",h("div",{class:"rows"},d.proposals.map(p=>line(
        p.tools.map(toolName).join(" → "),p.regression ? p.bad+" failed or downvoted. Check this workflow before reusing it." : p.ok+" completed · "+p.up+" rated helpful",
        !p.regression && h("button",{onclick:()=>{open(null); name.value=p.name;about.value=p.about;body.value=p.body;about.focus();}},"Review draft"),
        h("button",{onclick:()=>act(async()=>{await api("skills",{op:"dismiss",name:p.name});await reload();},"Dismissed")},"Dismiss")
      ))),null,"panel") : null,
      h("section", { class: "panel form" }, h("h2", {}, "Built-in skills"),
        ...d.builtins.map(s => h("details", {}, h("summary", {}, s.name + (d.skills.some(c => c.name === s.name) ? " (overridden)" : "")), h("p", {}, s.about), h("p", { class: "muted" }, s.body))))];
  }],

  settings: ["Settings", async (reload) => {
    const d = await api("controls");
    const set = (body) => api("controls", body);
    const names = { total: "All AI spending", images: "Images", "feature:memory": "Memory", "feature:gate": "Deciding whether to reply", "feature:jobs": "Background jobs", "feature:audit": "Audits" };
    const switchRow = (title, sub, on, change) => line(title, sub, toggle(on, title, change));
    const hours = (label, value) => h("select", { "aria-label": label }, h("option", { value: "" }, "Off"), Array.from({ length: 24 }, (_, i) => h("option", { value: i, selected: value === i }, `${String(i).padStart(2, "0")}:00`)));
    const from = hours("Quiet from", d.quiet?.[0]), to = hours("Quiet until", d.quiet?.[1]);
    const saveQuiet = () => {
      if (from.value === "" && to.value === "") return act(() => set({ quiet: null }), "Quiet hours off");
      if (from.value === "" || to.value === "") return;
      if (from.value === to.value) return toast("Pick two different hours");
      act(() => set({ quiet: [Number(from.value), Number(to.value)] }));
    };
    from.addEventListener("change", saveQuiet);
    to.addEventListener("change", saveQuiet);
    return [pageHead("Settings"), h("div", { class: "halves" },
      h("div", { class: "stack" },
        block("Replies", h("div", { class: "rows" },
          switchRow("Answer people", "Off pauses everyone but you, and all schedules", !d.paused, async (on) => { await set({ paused: !on }); setLive(!on); }),
          switchRow("Footer under long replies", "Shows what was used, with rating buttons", d.footer, (on) => set({ footer: on })),
          line("Quiet hours", "No scheduled posts between these hours, Dubai time", from, h("span", { class: "muted" }, "to"), to))),
        block("Automatic improvements",h("div",{class:"rows"},
          line(d.release?.status || "Controller unavailable", d.release ? "Running "+d.release.live.slice(0,8)+" · "+when(d.release.updated) : "Manual deployment only",
            d.release?.pr && h("a",{href:"https://github.com/fazin-ahamed/breezebot/pull/"+d.release.pr,target:"_blank",rel:"noopener"},"PR #"+d.release.pr)),
          switchRow("Open self-fix pull requests","Requires sandbox tests, build and offline replay",d.autoFix,on=>set({autoFix:on})),
          switchRow("Deploy eligible changes","Recheck the exact revision on Nest and roll back unhealthy builds",d.autoRelease,on=>set({autoRelease:on})),
          switchRow("Learn from outcomes","At most one daily proposal from repeated successes, failures or high cost",d.improve,on=>set({improve:on})))),
        block("Monthly limits, dollars", h("div", { class: "rows" }, d.limits.map((l) => line(names[l.scope] ?? l.scope, `${usd(l.spent, 3)} used this month`, moneyInput(`${names[l.scope] ?? l.scope} limit`, l.limit, (limit) => set({ scope: l.scope, limit }))))))),
      block("What members can use", h("div", { class: "rows" }, d.features.map((f) => switchRow(f.about[0].toUpperCase() + f.about.slice(1), `${plural(f.tools.length, "tool")}: ${f.tools.map(toolName).join(", ")}`, f.on, (on) => set({ feature: f.id, on }))))))];
  }],

  logs: ["Logs", async () => {
    const d = await api("activity");
    return [pageHead("Logs", "What was changed, and every call to a model."), h("div", { class: "stack" },
      block("Changes and moderation", d.audit.length ? table([["When", "tight"], ["Who", ""], ["Action", ""], ["Detail", ""]], d.audit.map((a) => [when(a.at), named(d.names, a.user), toolName(a.action), a.detail])) : empty("Nothing yet."), null, "panel flush"),
      block("Model calls", d.calls.length ? table([["When", "tight"], ["For", ""], ["Model", ""], ["Input", "num"], ["Cached", "num"], ["Output", "num"], ["Cost", "num"], ["Took", "num"]],
        d.calls.map((c) => [when(c.at), c.feature, [c.model, !c.ok && [" ", tag("Failed", "bad")]], num(c.input), num(c.cached), num(c.output), usd(c.cost, 4), secs(c.ms)])) : empty("No calls yet."), null, "panel flush"))];
  }],

  system: ["System", async () => {
    const d = await api("system");
    const fact = (label, value) => h("div", {}, h("dt", {}, label), h("dd", {}, value));
    const size = (n) => (n >= 1048576 ? `${(n / 1048576).toFixed(1)} MB` : `${Math.round(n / 1024)} KB`);
    const c = d.counts;
    return [pageHead("System", `${d.version}, ${d.runtime}`), h("div", { class: "stack" },
      h("dl", { class: "panel facts" }, fact("Running for", span(d.uptime)), fact("Memory in use", `${d.rssMiB} MiB`), fact("Answers recorded", num(c.turns)), fact("Memories", num(c.memories)), fact("Replaced memories", num(c.superseded)), fact("Skills", c.skills), fact("MCP servers", c.servers), fact("Waiting for a yes", c.confirmations), fact("VM seconds today", num(d.vmSeconds))),
      block("Process memory", d.samples.length > 1 ? memoryChart(d.samples, 256) : empty("The first readings appear a few minutes after start."), h("span", { class: "muted" }, "Last 2 days")),
      h("div", { class: "halves" },
        block("Connections", h("div", { class: "rows" }, d.integrations.map(([name, on, use]) => line(name, use, tag(on ? "Connected" : "Not set", on ? "good" : "warn"))))),
        h("div", { class: "stack" },
          block("Models", h("div", { class: "rows" }, d.models.map(([role, model]) => line(role, null, h("span", { class: "muted" }, model))))),
          block("Disk", h("div", { class: "rows" }, d.storage.map(([name, n]) => line(name, null, h("span", { class: "muted" }, size(n)))))))))];
  }],
};

// ---- routing ----
let current = "";
let turn = 0;
async function go(name, quiet) {
  if (!views[name]) name = "overview";
  const mine = ++turn;
  current = name;
  for (const a of document.querySelectorAll("#nav a")) {
    if (a.hash === `#${name}`) a.setAttribute("aria-current", "page"); else a.removeAttribute("aria-current");
  }
  document.title = `${views[name][0]}, Breezy`;
  $("#tip").hidden = true;
  const old = observers;
  observers = [];
  let content;
  try { content = await views[name][1](() => go(name, true)); }
  catch (e) { content = [pageHead("That page didn't load", `${e.message}. Reload to try again.`)]; }
  if (mine !== turn) return;
  old.forEach((o) => o.disconnect());
  const y = scrollY;
  $("#view").replaceChildren(...content);
  scrollTo(0, quiet ? y : 0);
}

function showLogin() {
  $("#app").hidden = true;
  $("#login").hidden = false;
  $("#code").focus();
}
async function start() {
  try { await api("controls"); } catch { return showLogin(); }
  $("#login").hidden = true;
  $("#app").hidden = false;
  go(location.hash.slice(1) || "overview");
}

$("#nav").append(...Object.entries(views).map(([key, [label]]) => h("a", { href: `#${key}` }, label)));
function theme(name) {
  document.documentElement.dataset.theme = name;
  $("#theme").textContent = name === "dark" ? "Light mode" : "Dark mode";
}
theme(localStorage.getItem("breezy-theme") ?? (matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "light"));
$("#theme").addEventListener("click", () => {
  const next = document.documentElement.dataset.theme === "dark" ? "light" : "dark";
  theme(next);
  localStorage.setItem("breezy-theme", next);
});
$("#logout").addEventListener("click", () => act(async () => { await api("logout", {}); showLogin(); }, "Signed out"));
addEventListener("hashchange", () => go(location.hash.slice(1)));
addEventListener("scroll", () => { $("#tip").hidden = true; }, { passive: true });
// Keep the overview fresh while it's on screen.
setInterval(() => { if (current === "overview" && !document.hidden && !$("#app").hidden && !$("#view").contains(document.activeElement)) go("overview", true); }, 60_000);
$("#login-form").addEventListener("submit", async (e) => {
  e.preventDefault();
  $("#login-error").textContent = "";
  try { await api("login", { code: $("#code").value.trim() }); $("#code").value = ""; start(); }
  catch (err) { $("#login-error").textContent = err.message; }
});
start();
