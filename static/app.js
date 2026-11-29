const $ = (sel, root = document) => root.querySelector(sel);
const esc = (value) =>
  String(value ?? "").replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" }[c]));

const state = { me: null, threads: [], selected: null };

async function api(path, options = {}) {
  const response = await fetch(path, {
    credentials: "same-origin",
    headers: { "content-type": "application/json" },
    ...options,
  });
  const data = await response.json().catch(() => ({}));
  if (!response.ok) throw new Error(data.error || `Request failed (${response.status})`);
  return data;
}

function show(screen) {
  for (const id of ["setup", "invite", "login", "forgot", "reset", "app"]) $(`#${id}`).classList.toggle("hidden", id !== screen);
}

const inviteToken = new URLSearchParams(location.search).get("token");
const resetToken = location.pathname.replace(/\/$/, "") === "/reset-password"
  ? new URLSearchParams(location.search).get("token")
  : null;

async function boot() {
  if (resetToken) return show("reset");
  if (location.pathname.replace(/\/$/, "") === "/invite" && inviteToken) return bootInvite();
  const status = await api("/api/setup/status");
  if (!status.initialized) return show("setup");
  try {
    state.me = await api("/api/auth/me");
    $("#who").textContent = `${state.me.name} · ${state.me.user_type}`;
    show("app");
    route();
  } catch {
    show("login");
  }
}

async function bootInvite() {
  try {
    const invite = await api(`/api/invites/${inviteToken}`);
    $("#invite-email").textContent = `${invite.email} · ${invite.user_type}`;
    show("invite");
  } catch (error) {
    show("login");
    $("#login-error").textContent = error.message;
  }
}

function route() {
  const view = (location.hash.replace(/^#\/?/, "") || "inbox").split("/")[0];
  document.querySelectorAll("[data-nav]").forEach((link) => {
    link.classList.toggle("active", link.dataset.nav === view);
  });
  const renderers = {
    inbox: renderInbox, people: renderPeople, logs: renderLogs, suppressions: renderSuppressions,
    stats: renderStats, domains: renderDomains, keys: renderKeys, templates: renderTemplates,
    lists: renderLists, playground: renderPlayground, settings: renderSettings, webhooks: renderWebhooks,
    audit: renderAudit, users: renderUsers,
  };
  (renderers[view] || renderInbox)();
}

// ── Inbox ────────────────────────────────────────────────────────────────────

async function renderInbox() {
  const view = $("#view");
  const newInbox = state.me && state.me.user_type === "admin"
    ? `<div class="row"><input id="inbox-email" placeholder="support@mail.example.com"><button class="primary small" id="add-inbox">New inbox</button></div>`
    : "";
  view.innerHTML = `<h2>Inbox</h2>${newInbox}<div class="split"><div class="list" id="threads"><p class="empty">Loading…</p></div><div class="detail" id="detail"><p class="empty">Select a conversation.</p></div></div>`;
  if (newInbox) {
    $("#add-inbox").addEventListener("click", async () => {
      try {
        await api("/api/inbox/inboxes", {
          method: "POST",
          body: JSON.stringify({ email: $("#inbox-email").value, displayName: $("#inbox-email").value.split("@")[0] }),
        });
        renderInbox();
      } catch (error) {
        alert(error.message);
      }
    });
  }
  try {
    const result = await api("/api/inbox/threads?limit=100");
    state.threads = result.data;
    $("#threads").innerHTML = state.threads.length
      ? state.threads.map((t) => threadRow(t)).join("")
      : `<p class="empty">No conversations yet. Send mail to an inbox address.</p>`;
    $("#threads").querySelectorAll(".thread").forEach((el) => {
      el.addEventListener("click", () => openThread(el.dataset.id));
    });
  } catch (error) {
    $("#threads").innerHTML = `<p class="error">${esc(error.message)}</p>`;
  }
}

function threadRow(t) {
  const unread = t.unread_count > 0 ? " ●" : "";
  return `<div class="thread" data-id="${esc(t.id)}">
    <b>${esc(t.name || t.counterparty_email || "(unknown)")}${unread}</b>
    <small>${esc(t.subject)}</small>
    <small>${esc(t.inbox_address || "")} · ${esc((t.last_message_at || "").slice(0, 16).replace("T", " "))}</small>
  </div>`;
}

async function openThread(id) {
  state.selected = id;
  document.querySelectorAll(".thread").forEach((el) => el.classList.toggle("active", el.dataset.id === id));
  const detail = $("#detail");
  detail.innerHTML = `<p class="empty">Loading…</p>`;
  try {
    const thread = await api(`/api/inbox/threads/${id}`);
    await api(`/api/inbox/threads/${id}/mark-read`, { method: "POST" });
    detail.innerHTML = `
      <h2>${esc(thread.subject)}</h2>
      <p class="muted">${esc(thread.email || "")} · ${esc(thread.inbox_address || "")}</p>
      ${thread.messages.map(messageHtml).join("")}
      <form class="reply" id="reply-form">
        <label>Reply to ${esc(thread.email || "")}
          <textarea name="text" required placeholder="Write a reply…"></textarea>
        </label>
        <button class="primary">Send reply</button>
        <p class="error" id="reply-error"></p>
      </form>`;
    $("#reply-form").addEventListener("submit", async (event) => {
      event.preventDefault();
      const text = event.target.text.value;
      try {
        await api("/api/inbox/compose", {
          method: "POST",
          body: JSON.stringify({ from: thread.inbox_address, to: thread.email, subject: `Re: ${thread.subject}`, text }),
        });
        await renderInbox();
        await openThread(id);
      } catch (error) {
        $("#reply-error").textContent = error.message;
      }
    });
  } catch (error) {
    detail.innerHTML = `<p class="error">${esc(error.message)}</p>`;
  }
}

function messageHtml(message) {
  const who = message.direction === "inbound" ? message.from : message.to;
  const body = message.body_html || message.body_text || "(empty)";
  return `<div class="msg">
    <div class="meta">${esc(who)} · ${esc((message.timestamp || "").slice(0, 16).replace("T", " "))} · ${esc(message.direction)}</div>
    <div class="body">${esc(body)}</div>
  </div>`;
}

// ── Logs ─────────────────────────────────────────────────────────────────────

async function renderLogs() {
  const view = $("#view");
  view.innerHTML = `<h2>Delivery logs</h2>
    <div class="row"><select id="status"><option value="">All statuses</option><option>sent</option><option>failed</option></select></div>
    <table><thead><tr><th>To</th><th>Subject</th><th>Status</th><th>When</th></tr></thead><tbody id="logs"></tbody></table>`;
  const load = async () => {
    const status = $("#status").value;
    const result = await api(`/api/logs?limit=100${status ? `&status=${status}` : ""}`);
    $("#logs").innerHTML = result.data.length
      ? result.data.map((l) => `<tr>
          <td>${esc(l.to_address)}</td><td>${esc(l.subject)}</td>
          <td><span class="badge ${esc(l.status)}">${esc(l.status)}</span></td>
          <td class="muted">${esc((l.sent_at || "").slice(0, 16).replace("T", " "))}</td></tr>`).join("")
      : `<tr><td colspan="4" class="empty">No sends yet.</td></tr>`;
  };
  $("#status").addEventListener("change", load);
  await load();
}

// ── Stats ────────────────────────────────────────────────────────────────────

async function renderStats() {
  const stats = await api("/api/stats?range=7d");
  const cards = [
    ["Emails sent", stats.totalEmails],
    ["Sent today", stats.sentToday],
    ["Failed today", stats.failedToday],
    ["Domains", `${stats.verifiedDomains}/${stats.totalDomains}`],
    ["Templates", stats.totalTemplates],
    ["Active keys", stats.totalKeys],
  ];
  $("#view").innerHTML = `<h2>Overview</h2><div class="cards">
    ${cards.map(([label, value]) => `<div class="stat"><b>${esc(value)}</b><span>${esc(label)}</span></div>`).join("")}
  </div>`;
}

// ── Domains ──────────────────────────────────────────────────────────────────

async function renderDomains() {
  const view = $("#view");
  view.innerHTML = `<h2>Domains</h2>
    <div class="row"><input id="domain-name" placeholder="mail.example.com"><button class="primary small" id="add-domain">Add domain</button></div>
    <table><thead><tr><th>Domain</th><th>Verified</th><th>DNS</th></tr></thead><tbody id="domains"></tbody></table>
    <p class="error" id="domain-error"></p>`;
  const load = async () => {
    const rows = await api("/api/domains");
    $("#domains").innerHTML = rows.length
      ? rows.map((d) => `<tr><td>${esc(d.name)}</td><td>${d.verified ? "yes" : "no"}</td><td class="muted">${esc(d.dns_status)}</td></tr>`).join("")
      : `<tr><td colspan="3" class="empty">No domains yet.</td></tr>`;
  };
  $("#add-domain").addEventListener("click", async () => {
    try {
      await api("/api/domains", { method: "POST", body: JSON.stringify({ name: $("#domain-name").value }) });
      $("#domain-name").value = "";
      load();
    } catch (error) {
      $("#domain-error").textContent = error.message;
    }
  });
  await load();
}

// ── API keys ─────────────────────────────────────────────────────────────────

async function renderKeys() {
  const view = $("#view");
  view.innerHTML = `<h2>API keys</h2>
    <div class="row">
      <input id="key-name" placeholder="Key name">
      <select id="key-type"><option value="live">live</option><option value="test">test</option></select>
      <select id="key-scope"><option value="global">global</option><option value="domain">domain</option></select>
      <button class="primary small" id="add-key">Create key</button>
    </div>
    <p class="error" id="key-error"></p><p id="new-key" class="muted"></p>
    <table><thead><tr><th>Name</th><th>Prefix</th><th>Type</th><th>Scope</th><th>Sends</th></tr></thead><tbody id="keys"></tbody></table>`;
  const load = async () => {
    const rows = await api("/api/keys");
    $("#keys").innerHTML = rows.length
      ? rows.map((k) => `<tr><td>${esc(k.name)}</td><td>${esc(k.key_prefix)}</td><td>${esc(k.key_type)}</td><td>${esc(k.scope)}</td><td>${k.send_count}</td></tr>`).join("")
      : `<tr><td colspan="5" class="empty">No keys yet.</td></tr>`;
  };
  $("#add-key").addEventListener("click", async () => {
    try {
      const created = await api("/api/keys", {
        method: "POST",
        body: JSON.stringify({ name: $("#key-name").value, type: $("#key-type").value, scope: $("#key-scope").value }),
      });
      $("#new-key").textContent = `Copy this key now — it is not shown again: ${created.key}`;
      $("#key-name").value = "";
      load();
    } catch (error) {
      $("#key-error").textContent = error.message;
    }
  });
  await load();
}

// ── Templates ────────────────────────────────────────────────────────────────

async function renderTemplates() {
  const view = $("#view");
  view.innerHTML = `<h2>Templates</h2>
    <div class="row">
      <input id="tpl-name" placeholder="Name"><input id="tpl-slug" placeholder="slug">
      <input id="tpl-subject" placeholder="Subject with {{variables}}">
      <button class="primary small" id="add-tpl">Add template</button>
    </div>
    <div class="row"><textarea id="tpl-html" placeholder="<p>Hello {{name}}</p>" style="min-height:70px"></textarea></div>
    <p class="error" id="tpl-error"></p>
    <table><thead><tr><th>Name</th><th>Slug</th><th>Subject</th><th>System</th></tr></thead><tbody id="templates"></tbody></table>`;
  const load = async () => {
    const rows = await api("/api/templates");
    $("#templates").innerHTML = rows.length
      ? rows.map((t) => `<tr><td>${esc(t.name)}</td><td>${esc(t.slug || "—")}</td><td>${esc(t.subject)}</td><td>${t.is_system ? "yes" : "no"}</td></tr>`).join("")
      : `<tr><td colspan="4" class="empty">No templates.</td></tr>`;
  };
  $("#add-tpl").addEventListener("click", async () => {
    try {
      await api("/api/templates", {
        method: "POST",
        body: JSON.stringify({
          name: $("#tpl-name").value,
          slug: $("#tpl-slug").value,
          subject: $("#tpl-subject").value,
          htmlBody: $("#tpl-html").value,
        }),
      });
      $("#tpl-name").value = $("#tpl-slug").value = $("#tpl-subject").value = $("#tpl-html").value = "";
      load();
    } catch (error) {
      $("#tpl-error").textContent = error.message;
    }
  });
  await load();
}

// ── People ───────────────────────────────────────────────────────────────────

async function renderPeople() {
  $("#view").innerHTML = `<h2>People</h2>
    <div class="row"><input id="people-search" placeholder="Search name or email">
      <button class="primary small" id="people-go">Search</button></div>
    <div id="person-panel"></div>
    <table><thead><tr><th>Person</th><th>Inbox</th><th>Emails</th><th>Last activity</th></tr></thead>
      <tbody id="people"></tbody></table>`;
  const load = async () => {
    const search = encodeURIComponent($("#people-search").value.trim());
    const result = await api(`/api/inbox/people?limit=100${search ? `&search=${search}` : ""}`);
    $("#people").innerHTML = result.data.length
      ? result.data.map((p) => `<tr class="clickable" data-id="${esc(p.id)}">
          <td><b>${esc(p.name || p.email)}</b><br><span class="muted">${esc(p.email)}</span></td>
          <td>${esc(p.inbox_address || "—")}</td><td>${p.email_count}</td>
          <td class="muted">${esc((p.last_email_at || "").slice(0, 16).replace("T", " "))}</td></tr>`).join("")
      : `<tr><td colspan="4" class="empty">No people yet.</td></tr>`;
    $("#people").querySelectorAll("tr[data-id]").forEach((row) => {
      row.addEventListener("click", () => showPerson(row.dataset.id));
    });
  };
  $("#people-go").addEventListener("click", load);
  $("#people-search").addEventListener("keydown", (event) => { if (event.key === "Enter") load(); });
  await load();
}

async function showPerson(id) {
  const panel = $("#person-panel");
  panel.innerHTML = `<p class="empty">Loading…</p>`;
  try {
    const person = await api(`/api/inbox/people/${id}/thread`);
    panel.innerHTML = `<h2 style="margin-top:20px">${esc(person.name || person.email)}</h2>
      <p class="muted">${esc(person.email)} · ${esc(person.inbox_address || "")}</p>
      ${person.messages.length
        ? person.messages.map((m) => `<div class="msg">
            <div class="meta">${esc(m.subject || "(no subject)")} · ${esc((m.timestamp || "").slice(0, 16).replace("T", " "))}</div>
            <div class="body">${esc(m.body_text || m.body_html || "(empty)")}</div></div>`).join("")
        : `<p class="empty">No messages from this person.</p>`}
      <hr style="border-color:var(--border);margin:20px 0">`;
  } catch (error) {
    panel.innerHTML = `<p class="error">${esc(error.message)}</p>`;
  }
}

// ── Suppressions ─────────────────────────────────────────────────────────────

async function renderSuppressions() {
  $("#view").innerHTML = `<h2>Suppressions</h2>
    <div class="row">
      <input id="sup-email" type="email" placeholder="blocked@example.com">
      <select id="sup-reason"><option value="manual">manual</option><option value="bounce">bounce</option><option value="complaint">complaint</option></select>
      <button class="primary small" id="sup-add">Suppress address</button>
      <a class="small" href="/api/suppressions/export.csv" style="margin-left:auto">Download CSV</a>
    </div>
    <div class="row"><input id="sup-search" placeholder="Search email"><button class="small" id="sup-go">Search</button></div>
    <p class="error" id="sup-error"></p>
    <table><thead><tr><th>Email</th><th>Reason</th><th>Added</th><th></th></tr></thead><tbody id="suppressions"></tbody></table>
    <h2 style="margin-top:28px">Bulk import</h2>
    <textarea id="sup-import" placeholder="one@example.com&#10;two@example.com" style="min-height:70px"></textarea>
    <button class="small" id="sup-import-go">Import addresses</button>
    <p class="muted" id="sup-import-result"></p>`;
  const load = async () => {
    const search = encodeURIComponent($("#sup-search").value.trim());
    const result = await api(`/api/suppressions?limit=100${search ? `&search=${search}` : ""}`);
    $("#suppressions").innerHTML = result.data.length
      ? result.data.map((s) => `<tr><td>${esc(s.email)}</td><td>${esc(s.reason)}</td>
          <td class="muted">${esc((s.created_at || "").slice(0, 16).replace("T", " "))}</td>
          <td><button class="small" data-remove="${esc(s.id)}">Remove</button></td></tr>`).join("")
      : `<tr><td colspan="4" class="empty">No suppressed addresses.</td></tr>`;
    $("#suppressions").querySelectorAll("[data-remove]").forEach((button) => {
      button.addEventListener("click", async () => {
        try {
          await api(`/api/suppressions/${button.dataset.remove}`, { method: "DELETE" });
          load();
        } catch (error) {
          $("#sup-error").textContent = error.message;
        }
      });
    });
  };
  $("#sup-add").addEventListener("click", async () => {
    try {
      await api("/api/suppressions", {
        method: "POST",
        body: JSON.stringify({ email: $("#sup-email").value, reason: $("#sup-reason").value }),
      });
      $("#sup-email").value = "";
      load();
    } catch (error) {
      $("#sup-error").textContent = error.message;
    }
  });
  $("#sup-go").addEventListener("click", load);
  $("#sup-search").addEventListener("keydown", (event) => { if (event.key === "Enter") load(); });
  $("#sup-import-go").addEventListener("click", async () => {
    const emails = $("#sup-import").value.split(/[\s,;]+/).filter(Boolean);
    try {
      const result = await api("/api/suppressions/import", {
        method: "POST",
        body: JSON.stringify({ emails, reason: "import" }),
      });
      $("#sup-import-result").textContent = `Imported ${result.imported} address(es).`;
      $("#sup-import").value = "";
      load();
    } catch (error) {
      $("#sup-error").textContent = error.message;
    }
  });
  await load();
}

// ── Lists ────────────────────────────────────────────────────────────────────

async function renderLists() {
  $("#view").innerHTML = `<h2>Lists</h2>
    <p class="muted">Group contacts for list-based sending and per-list unsubscribe handling.</p>
    <div class="row">
      <input id="list-name" placeholder="Newsletter">
      <input id="list-slug" placeholder="newsletter">
      <input id="list-description" placeholder="Description (optional)">
      <button class="primary small" id="list-add">Create list</button>
    </div>
    <p class="error" id="list-error"></p>
    <table><thead><tr><th>Name</th><th>Slug</th><th>Description</th><th>Created</th><th></th></tr></thead><tbody id="lists"></tbody></table>`;
  const load = async () => {
    const rows = await api("/api/lists");
    $("#lists").innerHTML = rows.length
      ? rows.map((l) => `<tr><td>${esc(l.name)}</td><td>${esc(l.slug || "—")}</td>
          <td class="muted">${esc(l.description || "—")}</td>
          <td class="muted">${esc((l.created_at || "").slice(0, 10))}</td>
          <td><button class="small" data-remove="${esc(l.id)}">Delete</button></td></tr>`).join("")
      : `<tr><td colspan="5" class="empty">No lists yet.</td></tr>`;
    $("#lists").querySelectorAll("[data-remove]").forEach((button) => {
      button.addEventListener("click", async () => {
        if (!confirm("Delete this list and its suppressions?")) return;
        try {
          await api(`/api/lists/${button.dataset.remove}`, { method: "DELETE" });
          load();
        } catch (error) {
          $("#list-error").textContent = error.message;
        }
      });
    });
  };
  $("#list-add").addEventListener("click", async () => {
    try {
      await api("/api/lists", {
        method: "POST",
        body: JSON.stringify({
          name: $("#list-name").value,
          slug: $("#list-slug").value || undefined,
          description: $("#list-description").value || undefined,
        }),
      });
      $("#list-name").value = $("#list-slug").value = $("#list-description").value = "";
      load();
    } catch (error) {
      $("#list-error").textContent = error.message;
    }
  });
  await load();
}

// ── Playground ───────────────────────────────────────────────────────────────

async function renderPlayground() {
  $("#view").innerHTML = `<h2>Playground</h2>
    <p class="muted">Send a test message through the full delivery pipeline without an API key.</p>
    <div class="row"><input id="pg-from" placeholder="hello@mail.example.com"></div>
    <div class="row"><input id="pg-to" type="email" placeholder="you@example.com">
      <input id="pg-subject" placeholder="Subject"></div>
    <div class="row"><input id="pg-template" placeholder="Template slug (optional)"></div>
    <textarea id="pg-html" placeholder="<p>Hello {{name}}</p>" style="min-height:90px"></textarea>
    <textarea id="pg-vars" placeholder='{"name": "Casey"}' style="min-height:60px"></textarea>
    <button class="primary small" id="pg-send">Send test</button>
    <p class="error" id="pg-error"></p>
    <pre id="pg-result" class="muted" style="white-space:pre-wrap"></pre>`;
  $("#pg-send").addEventListener("click", async () => {
    let variables;
    try {
      variables = $("#pg-vars").value.trim() ? JSON.parse($("#pg-vars").value) : undefined;
    } catch {
      $("#pg-error").textContent = "Variables must be valid JSON";
      return;
    }
    try {
      const result = await api("/api/playground/send", {
        method: "POST",
        body: JSON.stringify({
          from: $("#pg-from").value,
          to: $("#pg-to").value,
          subject: $("#pg-subject").value,
          html: $("#pg-html").value || undefined,
          templateSlug: $("#pg-template").value || undefined,
          variables,
        }),
      });
      $("#pg-error").textContent = "";
      $("#pg-result").textContent = JSON.stringify(result, null, 2);
    } catch (error) {
      $("#pg-error").textContent = error.message;
    }
  });
}

// ── Webhooks ─────────────────────────────────────────────────────────────────

async function renderWebhooks() {
  if (state.me.user_type !== "admin") {
    $("#view").innerHTML = `<h2>Webhooks</h2><p class="empty">Administrators only.</p>`;
    return;
  }
  $("#view").innerHTML = `<h2>Webhooks</h2>
    <div class="row"><input id="wh-url" placeholder="https://example.com/hooks/emailflare">
      <input id="wh-events" placeholder="events, comma separated (* for all)">
      <button class="primary small" id="wh-add">Add webhook</button></div>
    <p class="muted" id="wh-secret"></p><p class="error" id="wh-error"></p>
    <table><thead><tr><th>URL</th><th>Events</th><th>Active</th><th></th></tr></thead><tbody id="webhooks"></tbody></table>`;
  const load = async () => {
    const rows = await api("/api/webhooks");
    $("#webhooks").innerHTML = rows.length
      ? rows.map((w) => `<tr><td>${esc(w.url)}</td><td>${esc((w.events || []).join(", "))}</td>
          <td>${w.active ? "yes" : "no"}</td>
          <td><button class="small" data-remove="${esc(w.id)}">Delete</button></td></tr>`).join("")
      : `<tr><td colspan="4" class="empty">No webhooks yet.</td></tr>`;
    $("#webhooks").querySelectorAll("[data-remove]").forEach((button) => {
      button.addEventListener("click", async () => {
        try {
          await api(`/api/webhooks/${button.dataset.remove}`, { method: "DELETE" });
          load();
        } catch (error) {
          $("#wh-error").textContent = error.message;
        }
      });
    });
  };
  $("#wh-add").addEventListener("click", async () => {
    try {
      const events = $("#wh-events").value.split(",").map((e) => e.trim()).filter(Boolean);
      const created = await api("/api/webhooks", {
        method: "POST",
        body: JSON.stringify({ url: $("#wh-url").value, events: events.length ? events : undefined }),
      });
      $("#wh-secret").textContent = `Signing secret (copy now): ${created.secret}`;
      $("#wh-url").value = $("#wh-events").value = "";
      load();
    } catch (error) {
      $("#wh-error").textContent = error.message;
    }
  });
  await load();
}

// ── Audit ────────────────────────────────────────────────────────────────────

async function renderAudit() {
  if (state.me.user_type !== "admin") {
    $("#view").innerHTML = `<h2>Audit log</h2><p class="empty">Administrators only.</p>`;
    return;
  }
  $("#view").innerHTML = `<h2>Audit log</h2>
    <table><thead><tr><th>Action</th><th>Actor</th><th>Target</th><th>When</th></tr></thead><tbody id="audit"></tbody></table>`;
  const result = await api("/api/audit?limit=100");
  $("#audit").innerHTML = result.data.length
    ? result.data.map((a) => `<tr><td>${esc(a.action)}</td>
        <td class="muted">${esc(a.actor_id || "system")}</td>
        <td class="muted">${esc([a.target_type, a.target_id].filter(Boolean).join(" / ") || "—")}</td>
        <td class="muted">${esc((a.created_at || "").slice(0, 16).replace("T", " "))}</td></tr>`).join("")
    : `<tr><td colspan="4" class="empty">No audit entries yet.</td></tr>`;
}

// ── Users ────────────────────────────────────────────────────────────────────

async function renderUsers() {
  if (state.me.user_type !== "admin") {
    $("#view").innerHTML = `<h2>Users</h2><p class="empty">Administrators only.</p>`;
    return;
  }
  $("#view").innerHTML = `<h2>Users</h2>
    <p class="error" id="users-error"></p>
    <table><thead><tr><th>Name</th><th>Email</th><th>Role</th><th>Access</th><th></th></tr></thead><tbody id="users"></tbody></table>`;
  const load = async () => {
    const rows = await api("/api/admin/users");
    $("#users").innerHTML = rows.map((u) => `<tr>
      <td>${esc(u.name)}</td><td>${esc(u.email)}</td>
      <td><select data-role="${esc(u.id)}" ${u.id === state.me.id ? "disabled" : ""}>
        <option value="member" ${u.user_type === "member" ? "selected" : ""}>member</option>
        <option value="admin" ${u.user_type === "admin" ? "selected" : ""}>admin</option>
      </select></td>
      <td class="muted">${esc((u.access_types || []).join(", "))}</td>
      <td>${u.id === state.me.id ? `<span class="muted">you</span>` : `<button class="small" data-remove="${esc(u.id)}">Remove</button>`}</td>
    </tr>`).join("");
    $("#users").querySelectorAll("select[data-role]").forEach((select) => {
      select.addEventListener("change", async () => {
        try {
          await api(`/api/admin/users/${select.dataset.role}`, {
            method: "PATCH",
            body: JSON.stringify({ userType: select.value }),
          });
        } catch (error) {
          $("#users-error").textContent = error.message;
          load();
        }
      });
    });
    $("#users").querySelectorAll("[data-remove]").forEach((button) => {
      button.addEventListener("click", async () => {
        if (!confirm("Remove this user?")) return;
        try {
          await api(`/api/admin/users/${button.dataset.remove}`, { method: "DELETE" });
          load();
        } catch (error) {
          $("#users-error").textContent = error.message;
        }
      });
    });
  };
  await load();
}

// ── Settings ─────────────────────────────────────────────────────────────────

async function renderSettings() {
  const isAdmin = state.me && state.me.user_type === "admin";
  $("#view").innerHTML = `<h2>Settings</h2>
    <div class="cards">
      <div class="stat"><b>${esc(state.me.name)}</b><span>${esc(state.me.email)}</span></div>
      <div class="stat"><b>${esc(state.me.user_type)}</b><span>account type</span></div>
    </div>
    <h2 style="margin-top:28px">Two-factor authentication</h2>
    <div id="totp-panel" class="stat" style="max-width:560px"><p class="empty">Loading…</p></div>
    <h2 style="margin-top:28px">Change password</h2>
    <div class="stat" style="max-width:560px">
      <label>Current password<input id="pw-current" type="password" autocomplete="current-password"></label>
      <label>New password<input id="pw-new" type="password" minlength="8" autocomplete="new-password"></label>
      <button class="small" id="pw-change">Update password</button>
      <p class="error" id="pw-error"></p><p class="muted" id="pw-msg"></p>
    </div>
    ${isAdmin ? `<h2 style="margin-top:28px">Team invites</h2>
      <div class="row">
        <input id="invite-new-email" type="email" placeholder="teammate@example.com">
        <select id="invite-new-type"><option value="member">member</option><option value="admin">admin</option></select>
        <select id="invite-new-access"><option value="inbox">inbox</option><option value="inbox,send">inbox + send</option></select>
        <button class="primary small" id="invite-new">Invite</button>
      </div>
      <p class="muted" id="invite-link"></p><p class="error" id="invite-err"></p>
      <table><thead><tr><th>Email</th><th>Type</th><th>Access</th><th>Status</th><th>Expires</th></tr></thead><tbody id="invites"></tbody></table>`
    : ""}`;
  renderTotp();
  $("#pw-change").addEventListener("click", async () => {
    try {
      const result = await api("/api/auth/change-password", {
        method: "POST",
        body: JSON.stringify({
          currentPassword: $("#pw-current").value,
          newPassword: $("#pw-new").value,
        }),
      });
      $("#pw-error").textContent = "";
      $("#pw-msg").textContent = result.message || "Password updated.";
      $("#pw-current").value = $("#pw-new").value = "";
    } catch (error) {
      $("#pw-error").textContent = error.message;
    }
  });
  if (isAdmin) {
    $("#invite-new").addEventListener("click", async () => {
      try {
        const created = await api("/api/admin/invites", {
          method: "POST",
          body: JSON.stringify({
            email: $("#invite-new-email").value,
            userType: $("#invite-new-type").value,
            accessTypes: $("#invite-new-access").value.split(","),
          }),
        });
        $("#invite-link").textContent = `Invite link: ${created.acceptUrl}`;
        $("#invite-new-email").value = "";
        loadInvites();
      } catch (error) {
        $("#invite-err").textContent = error.message;
      }
    });
    loadInvites();
  }
}

async function loadInvites() {
  const rows = await api("/api/admin/invites");
  $("#invites").innerHTML = rows.length
    ? rows.map((i) => `<tr>
        <td>${esc(i.email)}</td><td>${esc(i.user_type)}</td>
        <td>${esc((i.access_types || []).join(", "))}</td>
        <td>${i.used ? "accepted" : "pending"}</td>
        <td class="muted">${esc((i.expires_at || "").slice(0, 10))}</td></tr>`).join("")
    : `<tr><td colspan="5" class="empty">No invites yet.</td></tr>`;
}

async function renderTotp() {
  const panel = $("#totp-panel");
  const { enabled } = await api("/api/auth/totp/status");
  if (enabled) {
    panel.innerHTML = `<p>Two-factor authentication is <b>on</b>.</p>
      <label>Current code to disable<input id="totp-code" inputmode="numeric" autocomplete="one-time-code" placeholder="123456"></label>
      <button class="small" id="totp-disable">Disable 2FA</button>
      <p class="error" id="totp-error"></p>`;
    $("#totp-disable").addEventListener("click", async () => {
      try {
        await api("/api/auth/totp/disable", { method: "POST", body: JSON.stringify({ code: $("#totp-code").value }) });
        renderTotp();
      } catch (error) {
        $("#totp-error").textContent = error.message;
      }
    });
    return;
  }
  panel.innerHTML = `<p>Two-factor authentication is <b>off</b>.</p>
    <button class="primary small" id="totp-start">Set up authenticator</button>
    <div id="totp-setup"></div><p class="error" id="totp-error"></p>`;
  $("#totp-start").addEventListener("click", async () => {
    try {
      const { secret, otpauthUrl } = await api("/api/auth/totp/setup", { method: "POST" });
      $("#totp-setup").innerHTML = `
        <p class="muted">Add this secret to your authenticator app, then enter the 6-digit code it shows.</p>
        <pre style="white-space:pre-wrap;word-break:break-all">${esc(secret)}</pre>
        <p class="muted" style="word-break:break-all">${esc(otpauthUrl)}</p>
        <div class="row"><input id="totp-code" inputmode="numeric" autocomplete="one-time-code" placeholder="123456"><button class="primary small" id="totp-enable">Enable 2FA</button></div>`;
      $("#totp-enable").addEventListener("click", async () => {
        try {
          const result = await api("/api/auth/totp/enable", { method: "POST", body: JSON.stringify({ code: $("#totp-code").value }) });
          panel.innerHTML = `<p>Two-factor authentication is <b>on</b>.</p>
            <p class="muted">Save these backup codes — each works once.</p>
            <pre style="white-space:pre-wrap">${result.backupCodes.map(esc).join("\n")}</pre>
            <button class="small" id="totp-done">Done</button>`;
          $("#totp-done").addEventListener("click", renderTotp);
        } catch (error) {
          $("#totp-error").textContent = error.message;
        }
      });
    } catch (error) {
      $("#totp-error").textContent = error.message;
    }
  });
}

// ── Wiring ───────────────────────────────────────────────────────────────────

$("#setup-form").addEventListener("submit", async (event) => {
  event.preventDefault();
  const form = event.target;
  try {
    await api("/api/setup", {
      method: "POST",
      body: JSON.stringify({ name: form.name.value, email: form.email.value, password: form.password.value }),
    });
    location.reload();
  } catch (error) {
    $("#setup-error").textContent = error.message;
  }
});

$("#login-form").addEventListener("submit", async (event) => {
  event.preventDefault();
  const form = event.target;
  try {
    await api("/api/auth/login", {
      method: "POST",
      body: JSON.stringify({ email: form.email.value, password: form.password.value }),
      headers: { "content-type": "application/json", "x-emailflare-otp": form.otp.value },
    });
    location.reload();
  } catch (error) {
    $("#login-error").textContent = error.message;
  }
});

$("#invite-form").addEventListener("submit", async (event) => {
  event.preventDefault();
  const form = event.target;
  try {
    await api(`/api/invites/${inviteToken}`, {
      method: "POST",
      body: JSON.stringify({ name: form.name.value, password: form.password.value }),
    });
    location.href = "/";
  } catch (error) {
    $("#invite-error").textContent = error.message;
  }
});

$("#forgot-link").addEventListener("click", (event) => {
  event.preventDefault();
  show("forgot");
});

$("#forgot-back").addEventListener("click", (event) => {
  event.preventDefault();
  show("login");
});

$("#forgot-form").addEventListener("submit", async (event) => {
  event.preventDefault();
  const form = event.target;
  try {
    const result = await api("/api/auth/forgot-password", {
      method: "POST",
      body: JSON.stringify({ email: form.email.value }),
    });
    $("#forgot-error").textContent = "";
    $("#forgot-msg").textContent = result.message || "Check your inbox for the reset link.";
  } catch (error) {
    $("#forgot-error").textContent = error.message;
  }
});

$("#reset-form").addEventListener("submit", async (event) => {
  event.preventDefault();
  const form = event.target;
  if (form.password.value !== form.confirm.value) {
    $("#reset-error").textContent = "Passwords do not match.";
    return;
  }
  try {
    await api("/api/auth/reset-password", {
      method: "POST",
      body: JSON.stringify({ token: resetToken, password: form.password.value }),
    });
    $("#reset-error").textContent = "";
    $("#reset-msg").textContent = "Password updated. You can sign in with the new password.";
    form.reset();
  } catch (error) {
    $("#reset-error").textContent = error.message;
  }
});

$("#logout").addEventListener("click", async () => {
  await api("/api/auth/logout", { method: "POST" });
  location.reload();
});

window.addEventListener("hashchange", route);
boot();