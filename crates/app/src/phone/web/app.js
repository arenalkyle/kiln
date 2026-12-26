"use strict";

// Everything from Kiln is set as text nodes; nothing here parses it as markup. Nothing of
// Kiln's state is kept on the phone, and an action is sent only while the user presses: none is
// queued or repeated. Only where to send notifications is told again when the page opens.

const SECTIONS = ["cards", "ghosts", "sessions", "todos", "usage"];
const LABELS = {
  decision: "Decision", pr: "Pull request", finding: "Finding", script: "Script",
  skill: "Skill", hook: "Hook", result: "Result",
};
/** Every how often the state is asked while all event streams are taken. */
const ASK_EVERY = 5000;
/** A stream that said nothing for this long, two beats and some slack, is dead. */
let quietAfter = 35000;
/** How soon a second press counts, so that a double tap is not two presses. */
const PRESS_AGAIN_AFTER = 500;

const state = { cards: [], ghosts: [], sessions: [], todos: [], usage: [] };
/** By card ID. */
const drafts = new Map();
const chosen = new Map();
const said = new Map();
/** Cards answered while on screen, folded to the question and the answer. */
const done = new Map();
/** Text typed on a card that went away. */
const lost = new Map();
/** What is being sent, so a second press does nothing. */
const busy = new Set();
/** The second press being waited for: `{of, confirm, body, from, timer}`. */
let armed = null;
let live = false;
let seen = null;

const byId = (id) => document.getElementById(id);

function h(tag, attrs, ...children) {
  const element = document.createElement(tag);
  for (const [name, value] of Object.entries(attrs || {})) {
    if (value === null || value === undefined || value === false) continue;
    if (name.startsWith("on")) element.addEventListener(name.slice(2), value);
    else element.setAttribute(name, value === true ? "" : value);
  }
  element.append(...children.flat().filter((c) => c !== null && c !== undefined && c !== false));
  return element;
}

/** A button that sends something: off while not connected. */
function act(label, press, attrs = {}) {
  return h("button", { type: "button", "data-act": true, onclick: press, ...attrs }, label);
}

const clock = (time) => new Date(time).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });

function age(since) {
  const minutes = Math.max(0, Math.floor((Date.now() - Date.parse(since)) / 60000));
  if (minutes < 60) return `${minutes} m`;
  return minutes < 1440 ? `${Math.floor(minutes / 60)} h` : `${Math.floor(minutes / 1440)} d`;
}

let refocusing = false;

/** Makes `box` hold one element for each item, building anew only those that changed. */
function sync(box, items) {
  const old = new Map([...box.children].map((c) => [c.dataset.key, c]));
  const typed = box.contains(document.activeElement);
  const next = items.map(({ key, data, build }) => {
    const sign = JSON.stringify(data);
    const was = old.get(key);
    if (was && was.sign === sign) return was;
    const element = build();
    element.dataset.key = key;
    element.sign = sign;
    if (was) {
      const active = was.contains(document.activeElement) ? document.activeElement : null;
      const range = active && active.tagName === "TEXTAREA"
        ? [active.selectionStart, active.selectionEnd] : null;
      // Pictures and opened details stay as they are, so that nothing under them moves.
      for (const part of was.querySelectorAll("[data-keep]")) {
        const fresh = element.querySelector(`[data-keep="${part.dataset.keep}"]`);
        if (!fresh) continue;
        if (fresh.dataset.sign === part.dataset.sign) fresh.replaceWith(part);
        else fresh.open = part.open;
      }
      was.replaceWith(element);
      const again = active && element.querySelector(`[data-f="${active.dataset.f}"]`);
      if (again) {
        refocusing = true;
        again.focus({ preventScroll: true });
        refocusing = false;
        if (range) again.setSelectionRange(...range);
      }
      old.set(key, element);
    }
    return element;
  });
  for (const child of [...box.children]) if (!next.includes(child)) child.remove();
  const at = typed ? next.findIndex((element) => element.contains(document.activeElement)) : -1;
  for (let i = at - 1; i >= 0; i--) {
    if (next[i].nextSibling !== next[i + 1]) box.insertBefore(next[i], next[i + 1]);
  }
  for (let i = at + 1; i < next.length; i++) {
    const place = i ? next[i - 1].nextSibling : box.firstChild;
    if (place !== next[i]) box.insertBefore(next[i], place);
  }
  const aside = box.id === "needs" && byId("aside-list").contains(document.activeElement);
  if (aside) announce(items, old);
  if (at < 0) return;
  announce(items.slice(0, at), old);
}

const URGENT_ABOVE = "New urgent card above.";
const announced = new Set();

function announce(above, old) {
  const fresh = above.filter((item) => item.urgent && !old.has(item.key));
  if (!fresh.length) return;
  for (const item of fresh) announced.add(item.key);
  byId("said").textContent = URGENT_ABOVE;
}

function unannounce(open) {
  const urgent = new Set(open.filter((card) => card.urgent).map((card) => `card-${card.id}`));
  for (const key of announced) if (!urgent.has(key)) announced.delete(key);
  if (!announced.size && byId("said").textContent === URGENT_ABOVE) byId("said").textContent = "";
}

function holding(update) {
  const listed = () => document.activeElement?.closest(".list") && document.activeElement;
  const top = listed()?.getBoundingClientRect().top;
  update();
  if (top !== undefined && listed()) window.scrollBy(0, listed().getBoundingClientRect().top - top);
}

function empty(text) {
  return { key: "empty", data: text, build: () => h("p", { class: "quiet" }, text) };
}

/** Sends one thing, once. Gives the answer, or nothing when it did not arrive or was refused. */
async function post(path, body) {
  if (!live) return null;
  byId("said").textContent = "";
  try {
    const answer = await fetch(path, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(body),
      signal: AbortSignal.timeout(100000),
    });
    if (answer.status === 401) return location.replace("/pair"), null;
    const given = await answer.json();
    if (given.answered) return { answered: given.answered };
    if (given.error) return (byId("said").textContent = given.error), null;
    return given;
  } catch {
    byId("said").textContent = "Kiln did not answer. It may not have been done.";
    return null;
  }
}

/** `settle` takes in the answer while `of` still counts as being sent. */
async function sending(of, path, body, settle) {
  if (busy.has(of)) return null;
  busy.add(of);
  render();
  const given = await post(path, body);
  if (settle) settle(given);
  busy.delete(of);
  render();
  return given;
}

function disarm() {
  if (armed) clearTimeout(armed.timer);
  armed = null;
}

/** Answers `card` with `option`; one that needs a second press is only armed by the first. */
async function answer(card, option, text) {
  const body = { option: option.key };
  if (text) body.text = text;
  if (card.pr) Object.assign(body, { head: card.pr.head, base: card.pr.base });
  const of = `${card.id}/${option.key}`;
  if (armed && armed.of === of && armed.body === JSON.stringify(body)) {
    if (Date.now() < armed.from) return;
    body.confirm = armed.confirm;
  }
  disarm();
  said.delete(card.id);
  const path = `/api/cards/${encodeURIComponent(card.id)}/answer`;
  await sending(card.id, path, body, (given) => settle(card, option, body, given));
}

function settle(card, option, body, given) {
  if (!given) return;
  const of = `${card.id}/${option.key}`;
  if (given.confirm) {
    delete body.confirm;
    armed = {
      of,
      confirm: given.confirm,
      body: JSON.stringify(body),
      from: Date.now() + PRESS_AGAIN_AFTER,
      timer: setTimeout(() => (disarm(), render()), given.within * 1000),
    };
  } else if (given.answered) {
    const { by, option: label } = given.answered;
    done.set(card.id, { card, line: `Already answered by ${by}: ${label}` });
    if ((drafts.get(card.id) || "").trim()) lost.set(card.id, drafts.get(card.id));
    drafts.delete(card.id);
  } else if (given.resolved) {
    done.set(card.id, { card, line: `Answered: ${option.label}` });
    drafts.delete(card.id);
  } else {
    said.set(card.id, given.note || "Not done yet.");
  }
}

const isArmed = (card, option) => armed !== null && armed.of === `${card.id}/${option.key}`;

/** The button of `option`, asking once more in the same place when it has to. */
function answerButton(card, option, label, text, attrs = {}) {
  const again = isArmed(card, option);
  return act(again ? `Confirm: ${option.label}` : label, () => answer(card, option, text && text()), {
    ...attrs,
    class: again ? "armed" : attrs.class,
    "data-f": `go-${option.key}`,
    // Keeps the button as wide as its second press needs.
    "data-confirm": option.confirm && `Confirm: ${option.label}`,
  });
}

function head(card) {
  return h("div", { class: "meta" },
    h("span", { class: "tag" }, LABELS[card.label] || card.label),
    card.urgent && h("span", { class: "urgent" }, "Urgent"),
    card.ticket && h("span", {}, card.ticket),
    card.session && h("span", {}, `Session ${card.session.slice(0, 8)}`),
    h("span", { class: "age", "data-since": card.created }, age(card.created)));
}

let viewer = null;
let opener = null;

function enlarge(img) {
  if (!viewer) {
    const size = h("button", {
      type: "button", class: "size", "aria-pressed": "false",
      onclick: () => size.setAttribute("aria-pressed", size.getAttribute("aria-pressed") !== "true"),
    }, h("img", {}));
    viewer = h("dialog", {
      class: "viewer", "aria-label": "Picture",
      onclick: (event) => {
        if (event.target === viewer || event.target === size.parentNode) viewer.close();
      },
      onclose: () => opener.focus({ preventScroll: true }),
    },
    h("button", { type: "button", onclick: () => viewer.close() }, "Close"),
    h("div", { class: "frame" }, size));
    document.body.append(viewer);
  }
  opener = img.parentNode;
  const size = viewer.querySelector(".size");
  size.setAttribute("aria-label", `Actual size: ${img.alt}`);
  size.setAttribute("aria-pressed", "false");
  size.firstChild.src = img.getAttribute("src");
  size.firstChild.alt = img.alt;
  viewer.showModal();
}

function picture(card, slot, name, loading, version) {
  const query = version ? `?v=${version}` : "";
  const alt = `${name} of: ${card.title}`;
  return h("figure", {},
    h("button", {
      type: "button", class: "enlarge", "data-f": `picture-${slot}`, "aria-label": `Enlarge ${alt}`,
      onclick: (event) => enlarge(event.currentTarget.firstChild),
    }, h("img", { loading, src: `/api/cards/${encodeURIComponent(card.id)}/picture/${slot}${query}`, alt })),
    h("figcaption", { class: "quiet" }, name));
}

const list = (title, lines) => lines.length > 0 && [h("h3", {}, title), h("ul", {}, lines.map((l) => h("li", {}, l)))];

const pairs = (lines) => lines.map(([name, value]) => `${name}: ${value}`);

function shown(card, told) {
  return told.pictures.map((p) => h("div", { class: "pictures" },
    p.slot
      ? picture(card, p.slot, p.caption || "Picture", "lazy", p.number)
      : [["Before", p.before], ["After", p.after]].map(([side, slot], i) =>
        picture(card, slot, p.caption ? `${side}: ${p.caption}` : side, "lazy", p.numbers[i]))));
}

function resultBox(card, told, kind) {
  if (kind === "pictures") {
    const sign = JSON.stringify(told.pictures);
    return h("div", { "data-keep": "result-pictures", "data-sign": sign }, shown(card, told));
  }
  if (kind === "changed") {
    return [list("Added", told.added), list("Removed", told.removed), list("Changed", told.changed)]
      .filter(Boolean).flat();
  }
  if (kind === "numbers") {
    return list("Numbers", told.numbers.map((n) =>
      `${n.label}: ${n.before === null ? n.after : `${n.before} → ${n.after}`}`));
  }
  if (kind === "notes") return list("Notes", told.notes);
  if (kind === "cost") return list("Cost", pairs(told.cost_lines));
  if (kind === "checks") return list("Checks", pairs(told.check_lines));
  const { tree } = told;
  return [
    h("h3", {}, "Parts"),
    tree && h("p", { class: "quiet" }, `${tree.finished} of ${tree.total} parts finished, ${tree.failed} failed`),
    told.parts.map((part) => h("details",
      { name: `parts-${card.id}`, "data-keep": `part-${part.at}`, "data-sign": JSON.stringify(part) },
      h("summary", { "data-f": `part-${part.at}` },
        [part.state, part.ticket || part.label, part.headline].filter(Boolean).join(" · ")),
      [shown(card, part), ...["changed", "numbers", "notes"].map((k) => resultBox(card, part, k))].flat())),
  ].flat();
}

function result(card) {
  const told = card.result;
  return [
    told.outcome !== "done" &&
      h("div", { class: "meta" }, h("span", { class: "tag" }, told.outcome === "failed" ? "Failed" : "Partial")),
    told.headline !== card.title && h("p", { class: "text" }, told.headline),
    told.boxes.map((kind) => resultBox(card, told, kind)),
    told.message && h("p", { class: "text" }, told.message),
    told.quiet_facts && h("p", { class: "quiet" }, told.quiet_facts),
  ].flat(2);
}

function evidence(card) {
  const { files, diff, image, script, mock } = card.evidence;
  const body = card.result ? "" : card.body;
  if (!body && !files.length && !diff && !image && !script && !mock) return null;
  return h("details", { "data-keep": "evidence", "data-sign": JSON.stringify([body, card.evidence]) },
    h("summary", { "data-f": "evidence" }, "Details"),
    body && h("p", { class: "text" }, body),
    files.length > 0 && h("pre", {}, files.join("\n")),
    diff && h("p", { class: "quiet" }, "The diff is on the computer"),
    mock && h("p", { class: "quiet" }, `${mock}: open it on the computer`),
    script && h("pre", {}, script),
    image && h("div", { class: "pictures" }, picture(card, "image", "Picture")));
}

function pullRequest(card) {
  const pr = card.pr;
  const { passed, failed, pending } = pr.checks;
  return [
    (pr.before || pr.after) && h("div",
      { class: "pictures", "data-keep": "pictures", "data-sign": `${pr.head} ${pr.before} ${pr.after}` },
      pr.before && picture(card, "before", "Before"),
      pr.after && picture(card, "after", "After")),
    h("p", { class: "quiet" },
      `Checks: ${passed} passed, ${failed} failed, ${pending} running. ` +
      `${pr.repo} #${pr.number} into ${pr.base}. +${pr.added} -${pr.removed}`),
    pr.note && h("p", { class: "warn" }, pr.note),
  ];
}

function later(card) {
  const label = card.put_aside ? "Bring back" : "Later";
  return act(label, () => sending(card.id, `/api/cards/${encodeURIComponent(card.id)}/aside`, { on: !card.put_aside }),
    { "data-f": "later" });
}

function decision(card) {
  const picked = card.options.find((o) => o.key === chosen.get(card.id));
  const text = () => (drafts.get(card.id) || "").trim();
  const other = { key: "other", label: "Something else" };
  const otherButton = answerButton(card, other, other.label, text);
  otherButton.dataset.off = text() ? "" : "1";
  const box = h("textarea", {
    "data-f": "text", rows: 2, "aria-label": "Your note or answer", placeholder: "Note or own answer",
    maxlength: 4000,
    oninput: () => {
      drafts.set(card.id, box.value);
      otherButton.dataset.off = text() ? "" : "1";
      offs();
    },
    onfocus: () => refocusing || setTimeout(() => box.scrollIntoView({ block: "center" }), 300),
  });
  box.value = drafts.get(card.id) || "";
  return [
    ...card.options.map((o) => h("label", { class: o === picked ? "option chosen" : "option" },
      h("input", {
        type: "radio", name: `card-${card.id}`, "data-f": `row-${o.key}`, checked: o === picked,
        onchange: () => (chosen.set(card.id, o.key), disarm(), render()),
      }),
      h("span", {},
        h("strong", {}, o.label),
        o.recommended && h("span", { class: "tag" }, "Recommended"),
        o.gives && h("small", {}, `Gives up ${o.gives}`),
        o.gets && h("small", {}, `Gets ${o.gets}`)))),
    evidence(card),
    box,
    picked && picked.effect && h("p", { class: "quiet" }, picked.effect),
    h("div", { class: "buttons" },
      picked
        ? answerButton(card, picked, picked.label, text, { class: "primary" })
        : h("button", { type: "button", class: "primary", disabled: true }, "Choose an option"),
      otherButton,
      answerButton(card, { key: "decline", label: "Decline" }, "Decline", text),
      later(card)),
  ];
}

function plain(card) {
  const merge = card.pr && card.options.find((o) => o.key === "merge");
  const lead = merge || card.options.find((o) => o.recommended) || card.options[0];
  const blocked = card.pr && card.pr.merge_blocked;
  const apart = card.options.filter((o) => o.key === "discard");
  return [
    card.pr && pullRequest(card),
    evidence(card),
    merge && blocked && h("p", { class: "warn" }, blocked),
    lead && lead.effect && h("p", { class: "quiet" }, lead.effect),
    h("div", { class: "buttons" },
      card.options.filter((o) => !apart.includes(o)).map((o) => {
        const button = answerButton(card, o, o.label, null, { class: o === lead ? "primary" : null });
        if (o === merge && blocked) button.dataset.off = "1";
        return button;
      }),
      later(card),
      apart.map((o) => answerButton(card, o, o.label, null, { class: "apart" }))),
  ].flat();
}

function cardElement(card) {
  return h("article", { "aria-label": card.title, "data-busy": busy.has(card.id) },
    head(card),
    h("h2", {}, card.title),
    card.answer && h("p", { class: "text" }, card.answer),
    ...(card.result ? result(card) : []),
    ...(card.free_answer ? decision(card) : plain(card)).filter(Boolean),
    said.has(card.id) && h("p", { class: "warn", role: "status" }, said.get(card.id)),
    busy.has(card.id) && h("p", { class: "quiet", role: "status" }, "Sending"));
}

function cardItem(card) {
  const data = [card, chosen.get(card.id), armed && armed.of, busy.has(card.id), said.get(card.id)];
  return { key: `card-${card.id}`, data, urgent: card.urgent, build: () => cardElement(card) };
}

function renderNeeds() {
  const cards = state.cards.filter((c) => !done.has(c.id));
  const ids = new Set(cards.map((c) => c.id));
  for (const [id, text] of drafts) {
    const was = text.trim() && !ids.has(id) && !done.has(id) && !busy.has(id);
    if (was) lost.set(id, text), drafts.delete(id);
  }
  // Decisions before the rest, urgent first, then the oldest.
  const order = (a, b) =>
    (a.kind === "info") - (b.kind === "info") || b.urgent - a.urgent || a.created.localeCompare(b.created);
  const open = cards.filter((c) => !c.put_aside).sort(order);
  const aside = cards.filter((c) => c.put_aside).sort(order);
  const items = [
    ...[...lost].map(([id, text]) => ({
      key: `lost-${id}`,
      data: text,
      build: () => h("article", {},
        h("p", { class: "warn" }, "That card was answered or replaced elsewhere. You had typed:"),
        h("p", { class: "text" }, text),
        h("button", { type: "button", onclick: () => (lost.delete(id), render()) }, "Dismiss")),
    })),
    ...open.filter((c) => c.urgent).map(cardItem),
    // Permission prompts and questions are answered on the computer.
    ...state.sessions.map((s) => ({
      key: `session-${s.session}`,
      data: s,
      build: () => h("article", {},
        h("div", { class: "meta" }, h("span", { class: "tag" }, "Waiting"), h("span", {}, s.label)),
        h("p", { class: "text" }, s.asks),
        h("p", { class: "quiet" }, "Answer this on the computer.")),
    })),
    ...[
      ...open.filter((c) => !c.urgent).map((card) => ({ card, item: cardItem(card) })),
      ...[...done].map(([id, { card, line }]) => ({
        card: { ...card, urgent: false },
        item: {
          key: `done-${id}`,
          data: line,
          build: () => h("article", { class: "pulse" }, h("h2", {}, card.title), h("p", { role: "status" }, line)),
        },
      })),
    ].sort((a, b) => order(a.card, b.card)).map(({ item }) => item),
  ];
  sync(byId("needs"), items.length ? items : [empty("Nothing needs you.")]);
  unannounce(open);
  byId("aside").hidden = !aside.length;
  byId("aside-count").textContent = `Put aside (${aside.length})`;
  sync(byId("aside-list"), aside.map(cardItem));
  const count = open.length + state.sessions.length;
  byId("count").hidden = !count;
  byId("count").textContent = count;
}

function ghost(run) {
  const of = `ghost-${run.ticket}`;
  const send = (path) => sending(of, path, { ticket: run.ticket });
  const finished = run.stage === "merged";
  const address = run.pr && /^https:\/\//.test(run.pr);
  const allow = async () => {
    const given = await send("/api/ghosts/allow");
    if (!given || !given.card) return;
    wanted = `card-${given.card}`;
    show();
  };
  return h("article", { "data-busy": busy.has(of) },
    h("div", { class: "meta" },
      h("span", { class: "tag" }, run.label),
      h("span", {}, run.ticket),
      run.stopped && h("span", { class: "warn" }, "Stopped"),
      run.failed && h("span", { class: "bad" }, "Failed")),
    h("h2", {}, run.title),
    h("p", { class: "quiet" }, `${run.tokens.toLocaleString()} tokens` +
      (run.cards.length ? `, ${run.cards.length} waiting on a card` : "")),
    run.pr && (address
      ? h("p", {}, h("a", { href: run.pr, target: "_blank", rel: "noreferrer noopener" }, "Pull request"))
      : h("p", {}, run.pr)),
    h("div", { class: "buttons" },
      !run.stopped && !run.failed && !finished && act("Stop", () => send("/api/ghosts/stop")),
      (run.failed || (run.stopped && !run.running)) && !finished &&
        (run.allowed
          ? act("Start", () => send("/api/ghosts/start"), { class: "primary" })
          : act("Allow…", allow, { class: "primary", "aria-label": `Allow ${run.ticket}` }))));
}

function renderGhosts() {
  const items = state.ghosts.map((run) => ({
    key: `ghost-${run.ticket}`, data: [run, busy.has(`ghost-${run.ticket}`)], build: () => ghost(run),
  }));
  sync(byId("ghosts"), items.length ? items : [empty("No Ghosts.")]);
}

function renderTodos() {
  const items = [];
  let band = null;
  for (const todo of state.todos) {
    const name = todo.band;
    if (name !== band) {
      items.push({ key: `band-${name}`, data: name, build: () => h("h3", {}, name) });
      band = name;
    }
    const of = `todo-${todo.nth}-${todo.text}`;
    items.push({
      key: of,
      data: [todo, busy.has(of)],
      build: () => h("article", { class: "todo", "data-busy": busy.has(of) },
        h("span", {}, todo.text),
        act("Done", () => sending(of, "/api/todos/tick", { text: todo.text, nth: todo.nth }),
          { "aria-label": `Done: ${todo.text}` })),
    });
  }
  sync(byId("todos"), items.length ? items : [empty("No open todos.")]);
}

function limit(name, value) {
  if (!value) return null;
  const resets = value.resets_at && new Date(value.resets_at * 1000)
    .toLocaleString([], { weekday: "short", hour: "2-digit", minute: "2-digit" });
  return h("div", {},
    h("p", {}, `${name}: ${value.used}% used` + (resets ? `, resets ${resets}` : "")),
    h("progress", { max: 100, value: Math.min(100, value.used), "aria-label": `${name} limit` }));
}

function renderUsage() {
  const items = state.usage
    .filter((u) => u.five_hour || u.seven_day || u.spend)
    .map((u) => ({
      key: `usage-${u.account}`,
      data: u,
      build: () => h("article", {},
        h("h2", {}, u.account || "Claude"),
        limit("5 hours", u.five_hour),
        limit("7 days", u.seven_day),
        limit("Spend", u.spend)),
    }));
  sync(byId("usage"), items.length ? items : [empty("No limits reported yet.")]);
}

/** Puts every button that sends off while not connected, or while it has its own reason. */
function offs() {
  for (const button of document.querySelectorAll("[data-act]")) {
    button.disabled = !live || button.dataset.off === "1" || button.closest("[data-busy]") !== null;
  }
}

function render() {
  holding(() => {
    renderNeeds();
    renderGhosts();
    renderTodos();
    renderUsage();
  });
  offs();
  if (live) takeBack();
  show();
}

/** The card, Session or Ghost a pressed notification is about, until it is on screen. */
let wanted = location.hash.slice(1);

function show() {
  const found = wanted && document.querySelector(`[data-key="${CSS.escape(wanted)}"]`);
  if (!found) return;
  wanted = "";
  history.replaceState(null, "", location.pathname);
  const view = found.closest("#view-ghosts") ? "ghosts" : "needs";
  document.querySelector(`nav button[data-view="${view}"]`).click();
  found.scrollIntoView({ block: "start" });
}

/** The service worker, once this phone can be notified. */
let worker = null;

/** The sections Kiln has sent since the page opened. */
const received = new Set();

/** Takes back the notifications of what no longer waits, once all that is in. */
async function takeBack() {
  if (!worker || !["cards", "ghosts", "sessions"].every((name) => received.has(name))) return;
  const waiting = new Set([
    ...state.cards.map((c) => `card-${c.id}`),
    ...state.sessions.map((s) => `session-${s.session}`),
    ...state.ghosts.filter((g) => g.failed).map((g) => `ghost-${g.ticket}`),
  ]);
  for (const shown of await worker.getNotifications()) {
    if (!waiting.has(shown.data)) shown.close();
  }
}

/** Where the push service reaches this phone, told to Kiln. */
async function tell(subscription) {
  const answer = await fetch("/api/push", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(subscription),
  });
  if (!answer.ok) throw new Error();
}

/**
 * Offers notifications where the browser has them: an iPhone only in the app added to the home
 * screen. The key is fetched first, as an iPhone asks for permission only within a press.
 */
async function notifications() {
  if (!("serviceWorker" in navigator && "PushManager" in window && "Notification" in window)) return;
  const answer = await fetch("/api/push");
  if (!answer.ok) return;
  const { key } = await answer.json();
  if (!key) return;
  const bytes = Uint8Array.from(atob(key.replace(/-/g, "+").replace(/_/g, "/")), (c) => c.charCodeAt(0));
  await navigator.serviceWorker.register("/sw.js");
  const registration = await navigator.serviceWorker.ready;
  navigator.serviceWorker.addEventListener("message", (event) => {
    wanted = event.data;
    show();
  });
  worker = registration;
  const button = byId("notify");
  button.addEventListener("click", async () => {
    try {
      await tell(await registration.pushManager.subscribe(
        { userVisibleOnly: true, applicationServerKey: bytes }));
      button.hidden = true;
    } catch {
      byId("said").textContent = "Notifications were not turned on. Check the phone's settings.";
    }
  });
  const had = await registration.pushManager.getSubscription();
  const same = had && new Uint8Array(had.options.applicationServerKey).join() === bytes.join();
  // Made for keys Kiln no longer has: it has to be asked for anew.
  if (had && !same) await had.unsubscribe();
  if (same) await tell(had);
  button.hidden = Boolean(same) && Notification.permission === "granted";
}

function connected(note = "") {
  live = true;
  seen = Date.now();
  document.body.classList.remove("stale");
  byId("status").textContent = note;
  offs();
}

function disconnected() {
  live = false;
  disarm();
  document.body.classList.add("stale");
  byId("status").textContent = seen
    ? `Not connected. Last state from ${clock(seen)}.` : "Not connected.";
  render();
}

let stream = null;
let again = null;
/** Counts the closes, so that an answer that was asked for before one is dropped. */
let closes = 0;

let quiet = null;

/** Gives the stream up when it says nothing for too long. */
function watch() {
  clearTimeout(quiet);
  quiet = setTimeout(() => {
    disconnected();
    connect();
  }, quietAfter);
}

/** Only what arrives shows the state is current; an opened stream alone does not. */
function alive() {
  connected();
  watch();
}

function close() {
  closes += 1;
  clearTimeout(again);
  clearTimeout(quiet);
  if (stream) stream.close();
  stream = null;
}

function connect() {
  close();
  const events = new EventSource("/api/events");
  stream = events;
  watch();
  events.addEventListener("beat", alive);
  for (const name of SECTIONS) {
    events.addEventListener(name, (event) => {
      state[name] = JSON.parse(event.data);
      received.add(name);
      alive();
      render();
    });
  }
  events.onerror = () => {
    // The browser tries again by itself, except after an answer that was not a stream.
    if (events.readyState === EventSource.CLOSED) ask(1);
    else disconnected();
  };
}

/**
 * Finds out why there is no stream. All four may be taken (503): then the state is asked for
 * every few seconds, and a stream is tried again now and then.
 */
async function ask(turn) {
  close();
  const mine = closes;
  try {
    const answer = await fetch("/api/state", { signal: AbortSignal.timeout(15000) });
    if (answer.status === 401) return location.replace("/pair");
    if (!answer.ok) throw new Error();
    const given = await answer.json();
    if (mine !== closes) return;
    for (const name of SECTIONS) {
      if (name in given) {
        state[name] = given[name];
        received.add(name);
      }
    }
    connected(`Live updates are busy. Refreshing every ${ASK_EVERY / 1000} s.`);
    render();
  } catch {
    if (mine !== closes) return;
    disconnected();
  }
  again = setTimeout(() => (turn % 6 ? ask(turn + 1) : connect()), ASK_EVERY);
}

for (const button of document.querySelectorAll("nav button")) {
  button.addEventListener("click", () => {
    for (const other of document.querySelectorAll("nav button")) {
      const on = other === button;
      if (on) other.setAttribute("aria-current", "page");
      else other.removeAttribute("aria-current");
      byId(`view-${other.dataset.view}`).hidden = !on;
    }
    byId("title").textContent = button.querySelector("span").textContent;
    byId("title").focus();
    window.scrollTo(0, 0);
  });
}

byId("add").addEventListener("submit", async (event) => {
  event.preventDefault();
  const input = byId("todo");
  const text = input.value.trim();
  if (!text) return;
  if (await sending("add", "/api/todos", { text })) input.value = "";
});

document.addEventListener("visibilitychange", () => {
  // A stream may die unseen while the phone sleeps, so it is opened anew.
  if (document.hidden) {
    close();
    disconnected();
  } else {
    connect();
  }
});
window.addEventListener("offline", () => (close(), disconnected()));
window.addEventListener("online", connect);
setInterval(() => {
  for (const element of document.querySelectorAll("[data-since]")) {
    element.textContent = age(element.dataset.since);
  }
}, 60000);

render();
connect();
// Without it the page works as before; the button stays away.
notifications().catch(() => {});
