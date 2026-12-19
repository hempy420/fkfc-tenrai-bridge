"use strict";

// The settings and log pages of this fork. Both need the admin password; it is kept for this
// browser tab only and sent with every request of these two pages.

const ADMIN_KEY = "fkfc-bridge-admin";
const LOG_LINES = 500;
let adminItems = [];
let adminLoaded = false;

function adminPassword() {
  try {
    return sessionStorage.getItem(ADMIN_KEY) || "";
  } catch {
    return "";
  }
}

function adminRemember(password) {
  try {
    if (password) sessionStorage.setItem(ADMIN_KEY, password);
    else sessionStorage.removeItem(ADMIN_KEY);
  } catch {}
}

async function adminCall(path, body) {
  const options = { headers: { Authorization: `Bearer ${adminPassword()}` }, cache: "no-store" };
  if (body !== undefined) {
    options.method = "POST";
    options.headers["Content-Type"] = "application/json";
    options.body = JSON.stringify(body);
  }
  const response = await fetch(path, options);
  let answer = {};
  try {
    answer = await response.json();
  } catch {}
  if (response.status === 401) adminRemember("");
  if (!response.ok) throw Object.assign(new Error(answer.error || `the bridge answered ${response.status}`), { status: response.status });
  return answer;
}

function adminSay(holder, tone, text) {
  const box = byId(holder);
  box.className = `admin-message ${tone}`;
  box.textContent = text;
  box.hidden = !text;
}

// Shows the password form, or the page's content once the password is known to work.
async function adminGate(page, load) {
  const gate = byId(`${page}-gate`);
  const content = byId(`${page}-content`);
  const off = byId(`${page}-off`);
  let status = { enabled: false };
  try {
    status = await (await fetch("/v1/admin", { cache: "no-store" })).json();
  } catch {}
  off.hidden = status.enabled;
  if (!status.enabled) {
    gate.hidden = true;
    content.hidden = true;
    return;
  }
  if (!adminPassword()) {
    gate.hidden = false;
    content.hidden = true;
    return;
  }
  try {
    await load();
    gate.hidden = true;
    content.hidden = false;
  } catch (error) {
    if (error.status === 401 || error.status === 429) {
      gate.hidden = false;
      content.hidden = true;
      adminSay(`${page}-gate-note`, "bad", error.status === 429 ? error.message : "That password is not right.");
    } else {
      gate.hidden = true;
      content.hidden = false;
      adminSay(`${page}-note`, "bad", error.message);
    }
  }
}

function adminValue(item) {
  const field = byId(`set-${item.key}`);
  if (item.kind === "switch") return field.checked;
  return field.value.trim();
}

function adminShown(item) {
  if (item.kind === "switch") return item.value === true;
  if (item.kind === "list") return (item.value || []).join("\n");
  return item.value || "";
}

function adminChanges() {
  const changes = {};
  for (const item of adminItems) {
    if (item.locked) continue;
    const now = adminValue(item);
    const before = adminShown(item);
    const same = item.kind === "list" ? now.split(/[\s,;]+/).filter(Boolean).join("\n") === before : now === before;
    if (!same) changes[item.key] = now;
  }
  return changes;
}

function adminMark() {
  const changes = adminChanges();
  for (const item of adminItems) byId(`set-${item.key}`).classList.toggle("admin-changed", item.key in changes);
  const count = Object.keys(changes).length;
  byId("settings-save").disabled = count === 0;
  byId("settings-save-restart").disabled = count === 0;
}

function adminRender(answer) {
  adminItems = answer.items;
  byId("settings-file").textContent = answer.file;
  const holder = byId("settings-groups");
  holder.replaceChildren();
  let group = null;
  let name = "";
  for (const item of adminItems) {
    if (item.group !== name) {
      name = item.group;
      group = el("section", "admin-group");
      group.append(el("h3", "", name));
      holder.append(group);
    }
    const row = el("div", "admin-row");
    const label = el("label", "", item.label);
    label.htmlFor = `set-${item.key}`;
    let field;
    if (item.kind === "switch") {
      field = el("input", "admin-check");
      field.type = "checkbox";
      field.checked = item.value === true;
    } else if (item.kind === "list") {
      field = el("textarea", "admin-input");
      field.value = adminShown(item);
      field.placeholder = "one per line";
    } else {
      field = el("input", "admin-input");
      field.type = "text";
      field.value = adminShown(item);
      field.placeholder = item.default || "";
    }
    field.id = `set-${item.key}`;
    field.disabled = item.locked;
    field.spellcheck = false;
    field.autocomplete = "off";
    field.addEventListener("input", adminMark);
    field.addEventListener("change", adminMark);
    const holderCell = el("div", "");
    holderCell.append(field);
    let help = item.help;
    if (item.locked) help += " Set on the command line, which wins over the settings file: change it there.";
    else if (item.default && item.kind !== "switch") help += ` Default: ${item.default}.`;
    row.append(label, holderCell, el("p", "admin-help", help));
    group.append(row);
  }
  byId("settings-restart").hidden = !answer.can_restart;
  byId("settings-save-restart").hidden = !answer.can_restart;
  if (answer.restart_needed) adminSay("settings-note", "warn", "Saved settings are waiting: the bridge uses them after a restart.");
  adminMark();
  adminLoaded = true;
}

async function adminLoadSettings() {
  adminRender(await adminCall("/v1/settings"));
}

async function adminSave(restart) {
  const changes = adminChanges();
  if (!Object.keys(changes).length) return;
  try {
    await adminCall("/v1/settings", { changes, restart });
    if (restart) return adminWaitForRestart("Saved. The bridge is restarting");
    await adminLoadSettings();
    adminSay("settings-note", "good", "Saved. The bridge uses the new settings after a restart.");
  } catch (error) {
    adminSay("settings-note", "bad", `Not saved: ${error.message}`);
    if (error.status === 401) adminGate("settings", adminLoadSettings);
  }
}

async function adminRestart() {
  if (!confirm("Restart the bridge now? Rigs reconnect by themselves after a few seconds.")) return;
  try {
    await adminCall("/v1/restart", {});
    adminWaitForRestart("The bridge is restarting");
  } catch (error) {
    adminSay("settings-note", "bad", error.message);
  }
}

// A restarted bridge answers again with a short uptime.
async function adminWaitForRestart(text) {
  adminSay("settings-note", "warn", `${text}...`);
  for (let attempt = 0; attempt < 40; attempt += 1) {
    await new Promise((resolve) => setTimeout(resolve, 1500));
    try {
      const summary = await (await fetch("/v1/stats", { cache: "no-store" })).json();
      if (summary.uptime_seconds < 30) {
        await adminLoadSettings();
        adminSay("settings-note", "good", "The bridge has restarted with the saved settings.");
        return;
      }
    } catch {}
  }
  adminSay("settings-note", "bad", "The bridge has not come back. Look at its log on the machine it runs on.");
}

async function adminLoadLog() {
  const box = byId("log-lines");
  const atEnd = box.scrollTop + box.clientHeight >= box.scrollHeight - 30;
  const answer = await adminCall(`/v1/log?lines=${LOG_LINES}`);
  box.textContent = answer.lines.join("\n");
  if (atEnd) box.scrollTop = box.scrollHeight;
  adminSay("log-note", "", "");
}

// Called when a page is opened; the settings form is not reloaded under someone typing.
function adminShow(page) {
  if (page === "settings") adminGate("settings", adminLoadSettings);
  if (page === "log") adminGate("log", adminLoadLog);
}

// Called with every refresh of the dashboard.
function adminRefresh(page) {
  if (page === "log" && adminPassword() && !byId("log-content").hidden) adminLoadLog().catch(() => adminGate("log", adminLoadLog));
}

document.addEventListener("DOMContentLoaded", () => {
  for (const page of ["settings", "log"]) {
    byId(`${page}-login`).addEventListener("submit", (event) => {
      event.preventDefault();
      const field = byId(`${page}-password`);
      adminRemember(field.value);
      field.value = "";
      adminSay(`${page}-gate-note`, "", "");
      adminShow(page);
    });
  }
  byId("settings-save").addEventListener("click", () => adminSave(false));
  byId("settings-save-restart").addEventListener("click", () => adminSave(true));
  byId("settings-restart").addEventListener("click", adminRestart);
  byId("settings-lock").addEventListener("click", () => {
    adminRemember("");
    adminShow("settings");
  });
  byId("log-refresh").addEventListener("click", () => adminShow("log"));
});
