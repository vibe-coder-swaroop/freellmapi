/* FreeLLMAPI dashboard — vanilla JS, no build step */
(function () {
  'use strict';

  const el = (id) => document.getElementById(id);
  const state = {
    models: [],
    selectedModel: 'auto',
    messages: [],
    streaming: false,
    abort: null,
    view: 'chat',
    apiKey: '',
  };

  // API key can be injected via ?key= or localStorage for the dashboard UI.
  try {
    const params = new URLSearchParams(location.search);
    const qk = params.get('key');
    if (qk) localStorage.setItem('freellmapi_key', qk);
    state.apiKey = localStorage.getItem('freellmapi_key') || '';
  } catch (_) {}

  function authHeaders(extra) {
    const h = Object.assign({ 'Content-Type': 'application/json' }, extra || {});
    if (state.apiKey) h['Authorization'] = 'Bearer ' + state.apiKey;
    return h;
  }

  function showError(msg) {
    const bar = el('error-bar');
    el('error-text').textContent = msg;
    bar.classList.remove('hidden');
  }
  function hideError() { el('error-bar').classList.add('hidden'); }

  // ── Markdown (minimal, XSS-safe) ──
  function escapeHtml(t) {
    return t.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;');
  }
  function inlineFormat(t) {
    t = t.replace(/`([^`]+)`/g, '<code class="inline-code">$1</code>');
    t = t.replace(/\*\*(.+?)\*\*/g, '<strong>$1</strong>');
    t = t.replace(/\*(.+?)\*/g, '<em>$1</em>');
    t = t.replace(/~~(.+?)~~/g, '<del>$1</del>');
    t = t.replace(/\[([^\]]+)\]\((https?:[^)]+)\)/g, '<a href="$2" target="_blank" rel="noopener">$1</a>');
    return t;
  }
  function renderMarkdown(text) {
    if (!text) return '';
    const blocks = [];
    let s = text.replace(/```(\w*)\n?([\s\S]*?)```/g, (_, lang, code) => {
      const idx = blocks.length;
      const language = lang || 'plaintext';
      blocks.push('<div class="code-block"><div class="code-header"><span>' + escapeHtml(language) +
        '</span><button class="copy-btn" data-copy="' + idx + '">Copy</button></div><pre><code>' +
        escapeHtml(code.replace(/\s+$/, '')) + '</code></pre></div>');
      return '\u0000BLOCK' + idx + '\u0000';
    });
    // open code fence during streaming
    if (/```[\s\S]*$/.test(s) && !/```[\s\S]*```[\s\S]*$/.test(s)) {
      s = s.replace(/```(\w*)\n?([\s\S]*)$/, (_, lang, code) => {
        const idx = blocks.length;
        blocks.push('<div class="code-block"><div class="code-header"><span>' + escapeHtml(lang || 'plaintext') +
          '</span></div><pre><code>' + escapeHtml(code) + '<span class="cursor-blink">|</span></code></pre></div>');
        return '\u0000BLOCK' + idx + '\u0000';
      });
    }
    const lines = s.split('\n');
    const out = [];
    let inList = null, inQuote = false;
    const closeLists = () => { if (inList) { out.push('</' + inList + '>'); inList = null; } };
    const closeQuote = () => { if (inQuote) { out.push('</blockquote>'); inQuote = false; } };
    for (const raw of lines) {
      const line = raw;
      if (line.indexOf('\u0000BLOCK') !== -1) { closeLists(); closeQuote(); out.push(line); continue; }
      let m;
      if ((m = line.match(/^(#{1,6})\s+(.+)$/))) {
        closeLists(); closeQuote();
        const lvl = m[1].length;
        out.push('<h' + lvl + '>' + inlineFormat(escapeHtml(m[2])) + '</h' + lvl + '>');
      } else if (/^(-{3,}|\*{3,}|_{3,})\s*$/.test(line)) {
        closeLists(); closeQuote(); out.push('<hr/>');
      } else if ((m = line.match(/^>\s?(.*)$/))) {
        closeLists();
        if (!inQuote) { out.push('<blockquote>'); inQuote = true; }
        out.push('<p>' + inlineFormat(escapeHtml(m[1])) + '</p>');
      } else if ((m = line.match(/^\s*[-*+]\s+(.+)$/))) {
        closeQuote();
        if (inList !== 'ul') { closeLists(); out.push('<ul>'); inList = 'ul'; }
        out.push('<li>' + inlineFormat(escapeHtml(m[1])) + '</li>');
      } else if ((m = line.match(/^\s*\d+\.\s+(.+)$/))) {
        closeQuote();
        if (inList !== 'ol') { closeLists(); out.push('<ol>'); inList = 'ol'; }
        out.push('<li>' + inlineFormat(escapeHtml(m[1])) + '</li>');
      } else if (!line.trim()) {
        closeLists(); closeQuote();
      } else {
        closeLists(); closeQuote();
        out.push('<p>' + inlineFormat(escapeHtml(line)) + '</p>');
      }
    }
    closeLists(); closeQuote();
    let html = out.join('\n');
    // restore blocks (escapeHtml was NOT applied to our generated block html)
    blocks.forEach((b, i) => { html = html.replace('\u0000BLOCK' + i + '\u0000', b); });
    return html;
  }

  // ── Models ──
  async function fetchModels() {
    try {
      const res = await fetch('/v1/models', { headers: authHeaders() });
      if (!res.ok) return;
      const data = await res.json();
      state.models = (data.data || []).map((m) => ({
        id: m.id, name: m.name || m.id, owned_by: m.owned_by,
        context_window: m.context_window,
      }));
      renderModelDropdown();
      const count = state.models.length - 1; // exclude auto
      if (count > 0) el('welcome-subtitle').textContent =
        'Routing across free-tier providers with automatic fallback. ' + count + ' models available.';
    } catch (_) {}
  }
  function renderModelDropdown() {
    const dd = el('model-dropdown');
    dd.innerHTML = '';
    state.models.forEach((m) => {
      const btn = document.createElement('button');
      btn.type = 'button';
      btn.className = 'model-option' + (m.id === state.selectedModel ? ' active' : '');
      btn.setAttribute('role', 'option');
      const ctx = m.context_window ? Math.round(m.context_window / 1024) + 'K ctx · ' : '';
      btn.innerHTML = '<div class="model-option-name">' + escapeHtml(m.name) + '</div>' +
        '<div class="model-option-meta"><span class="model-provider-badge">' + escapeHtml(m.owned_by) +
        '</span><span>' + ctx + '</span></div>';
      btn.addEventListener('click', () => {
        state.selectedModel = m.id;
        el('model-label').textContent = m.name;
        el('input-model-label').textContent = m.id === 'auto' ? 'Auto (router picks best)' : m.id;
        dd.classList.add('hidden');
        el('model-btn').setAttribute('aria-expanded', 'false');
        renderModelDropdown();
      });
      dd.appendChild(btn);
    });
  }
  el('model-btn').addEventListener('click', () => {
    const dd = el('model-dropdown');
    const open = dd.classList.toggle('hidden');
    el('model-btn').setAttribute('aria-expanded', String(!dd.classList.contains('hidden')));
  });
  document.addEventListener('click', (e) => {
    if (!el('model-selector').contains(e.target)) {
      el('model-dropdown').classList.add('hidden');
      el('model-btn').setAttribute('aria-expanded', 'false');
    }
  });

  // ── Chat rendering ──

  function renderMessages() {
    const list = el('messages-list');
    list.innerHTML = '';
    state.messages.forEach((msg, idx) => {
      const row = document.createElement('div');
      row.className = 'message-row';
      const isUser = msg.role === 'user';
      const avatar = document.createElement('div');
      avatar.className = 'message-avatar';
      avatar.innerHTML = '<div class="' + (isUser ? 'avatar-user' : 'avatar-ai') + '">' +
        (isUser ? '👤' : '✦') + '</div>';
      const content = document.createElement('div');
      content.className = 'message-content';
      const role = document.createElement('div');
      role.className = 'message-role';
      role.textContent = isUser ? 'You' : 'FreeLLMAPI';
      const body = document.createElement('div');
      body.className = 'message-body';
      if (isUser) {
        const p = document.createElement('p');
        p.className = 'user-text';
        p.textContent = msg.content;
        body.appendChild(p);
      } else {
        const md = document.createElement('div');
        md.className = 'markdown-body';
        md.innerHTML = renderMarkdown(msg.content) + (msg.isStreaming ? '<span class="typing-cursor"></span>' : '');
        body.appendChild(md);
      }
      content.appendChild(role);
      content.appendChild(body);
      if (!isUser && !msg.isStreaming && msg.content) {
        const actions = document.createElement('div');
        actions.className = 'message-actions';
        const copyBtn = document.createElement('button');
        copyBtn.className = 'msg-action-btn';
        copyBtn.textContent = 'Copy';
        copyBtn.addEventListener('click', () => {
          navigator.clipboard.writeText(msg.content);
          copyBtn.textContent = 'Copied!';
          setTimeout(() => (copyBtn.textContent = 'Copy'), 1500);
        });
        actions.appendChild(copyBtn);
        if (idx === state.messages.length - 1) {
          const regen = document.createElement('button');
          regen.className = 'msg-action-btn';
          regen.textContent = 'Regenerate';
          regen.addEventListener('click', () => regenerate());
          actions.appendChild(regen);
        }
        if (msg.model) {
          const tag = document.createElement('span');
          tag.className = 'msg-model-tag';
          tag.textContent = 'via ' + (msg.model === 'auto' ? 'Auto' : msg.model);
          actions.appendChild(tag);
        }
        content.appendChild(actions);
      }
      row.appendChild(avatar);
      row.appendChild(content);
      list.appendChild(row);
    });
    const main = el('view-chat');
    main.scrollTop = main.scrollHeight;
  }
  function updateWelcome() {
    const has = state.messages.length > 0;
    el('welcome-screen').classList.toggle('hidden', has);
    el('messages-list').classList.toggle('hidden', !has);
  }

  // ── Send ──
  async function send(content) {
    content = (content || '').trim();
    if (!content || state.streaming) return;
    hideError();
    const userMsg = { role: 'user', content };
    const assistantMsg = { role: 'assistant', content: '', model: state.selectedModel, isStreaming: true };
    state.messages.push(userMsg, assistantMsg);
    updateWelcome();
    renderMessages();
    state.streaming = true;
    setSendingUI(true);

    const controller = new AbortController();
    state.abort = controller;

    const history = state.messages
      .filter((m) => m !== assistantMsg)
      .map((m) => ({ role: m.role, content: m.content }));

    try {
      const res = await fetch('/v1/chat/completions', {
        method: 'POST',
        headers: authHeaders(),
        body: JSON.stringify({
          model: state.selectedModel,
          messages: history,
          stream: true,
        }),
        signal: controller.signal,
      });
      if (!res.ok) {
        const errData = await res.json().catch(() => null);
        throw new Error((errData && errData.error && errData.error.message) || ('HTTP ' + res.status));
      }
      const reader = res.body.getReader();
      const decoder = new TextDecoder();
      let buffer = '';
      let full = '';
      while (true) {
        const { done, value } = await reader.read();
        if (done) break;
        buffer += decoder.decode(value, { stream: true });
        const lines = buffer.split('\n');
        buffer = lines.pop() || '';
        for (const raw of lines) {
          const line = raw.trim();
          if (!line.startsWith('data:')) continue;
          const data = line.slice(5).trim();
          if (!data || data === '[DONE]') continue;
          try {
            const parsed = JSON.parse(data);
            if (parsed.error) throw new Error(parsed.error.message || 'stream error');
            const choice = parsed.choices && parsed.choices[0];
            if (choice) {
              const delta = choice.delta && choice.delta.content;
              const reasoning = choice.delta && (choice.delta.reasoning || choice.delta.reasoning_content);
              if (delta) full += delta;
              else if (reasoning) full += reasoning;
              if (delta || reasoning) {
                assistantMsg.content = full;
                renderMessages();
              }
            }
          } catch (e) { /* skip malformed chunk */ }
        }
      }
      assistantMsg.content = full;
    } catch (err) {
      if (err.name === 'AbortError') {
        // keep partial
      } else {
        showError(err.message || 'Request failed');
        state.messages = state.messages.filter((m) => m !== assistantMsg);
      }
    } finally {
      assistantMsg.isStreaming = false;
      state.streaming = false;
      state.abort = null;
      setSendingUI(false);
      renderMessages();
    }
  }
  function regenerate() {
    if (state.streaming) return;
    // find last user message
    let lastUser = null;
    for (let i = state.messages.length - 1; i >= 0; i--) {
      if (state.messages[i].role === 'user') { lastUser = state.messages[i]; break; }
    }
    if (!lastUser) return;
    // drop messages after last user, then resend
    const idx = state.messages.lastIndexOf(lastUser);
    state.messages = state.messages.slice(0, idx);
    send(lastUser.content);
  }
  function setSendingUI(sending) {
    el('stop-btn').classList.toggle('hidden', !sending);
    el('send-btn').classList.toggle('hidden', sending);
    el('chat-input').disabled = sending;
  }
  el('stop-btn').addEventListener('click', () => {
    if (state.abort) state.abort.abort();
  });

  // ── Input ──
  const input = el('chat-input');
  input.addEventListener('input', () => {
    input.style.height = 'auto';
    input.style.height = Math.min(input.scrollHeight, 200) + 'px';
  });
  input.addEventListener('keydown', (e) => {
    if (e.key === 'Enter' && !e.shiftKey) { e.preventDefault(); submit(); }
  });
  el('chat-form').addEventListener('submit', (e) => { e.preventDefault(); submit(); });
  function submit() {
    const text = input.value;
    if (!text.trim() || state.streaming) return;
    input.value = '';
    input.style.height = 'auto';
    send(text);
  }
  el('new-chat-btn').addEventListener('click', () => {
    if (state.streaming && state.abort) state.abort.abort();
    state.messages = [];
    hideError();
    updateWelcome();
    setView('chat');
  });
  el('retry-btn').addEventListener('click', regenerate);
  el('dismiss-btn').addEventListener('click', hideError);

  // ── Suggestions ──
  const suggestions = [
    { title: 'Explain a concept', text: 'Explain how transformer attention works in simple terms' },
    { title: 'Write code', text: 'Write a Python function that finds the longest palindrome in a string' },
    { title: 'Help me decide', text: 'Compare React vs Vue for building a SaaS dashboard' },
    { title: 'Creative writing', text: 'Write a short sci-fi story about AI discovering emotions' },
  ];
  function renderSuggestions() {
    const grid = el('suggestions');
    suggestions.forEach((s) => {
      const btn = document.createElement('button');
      btn.type = 'button';
      btn.className = 'suggestion-card';
      btn.innerHTML = '<div class="suggestion-icon">✦</div><div><div class="suggestion-title">' +
        escapeHtml(s.title) + '</div><div class="suggestion-desc">' + escapeHtml(s.text) + '</div></div>';
      btn.addEventListener('click', () => send(s.text));
      grid.appendChild(btn);
    });
  }

  // ── Views / tabs ──
  function setView(view) {
    state.view = view;
    ['chat', 'dashboard', 'docs'].forEach((v) => {
      el('view-' + v).classList.toggle('hidden', v !== view);
      document.querySelector('.tab[data-view="' + v + '"]').classList.toggle('active', v === view);
    });
    el('chat-footer').classList.toggle('hidden', view !== 'chat');
    if (view === 'dashboard') loadDashboard();
    else if (view === 'docs') {
      el('base-url').textContent = location.origin + '/v1';
    }
  }
  document.querySelectorAll('.tab').forEach((tab) => {
    tab.addEventListener('click', () => setView(tab.dataset.view));
  });

  // ── Dashboard ──
  function statCard(label, value) {
    return '<div class="stat-card"><div class="stat-value">' + escapeHtml(String(value)) +
      '</div><div class="stat-label">' + escapeHtml(label) + '</div></div>';
  }
  async function loadDashboard() {
    renderModelDropdown();
    let health, stats, requests;
    try {
      const headers = authHeaders();
      const [hRes, sRes, rRes] = await Promise.all([
        fetch('/api/health', { headers }),
        fetch('/api/stats', { headers }),
        fetch('/api/requests?limit=25', { headers }),
      ]);
      health = await hRes.json().catch(() => null);
      stats = sRes.ok ? await sRes.json() : null;
      requests = rRes.ok ? await rRes.json() : null;
    } catch (_) {}

    const cards = [];
    if (health) {
      cards.push(statCard('Status', health.status));
      cards.push(statCard('Providers', health.totalProviders));
      cards.push(statCard('Models', health.totalModels));
      cards.push(statCard('Uptime', health.uptimeSeconds + 's'));
      cards.push(statCard('Open circuits', health.openCircuits));
      if (health.cache) {
        cards.push(statCard('Cache entries', health.cache.entries));
        cards.push(statCard('Cache hits', health.cache.hits));
      }
    }
    if (stats) {
      cards.push(statCard('Requests', stats.totalRequests));
      cards.push(statCard('Fallbacks', stats.totalFallbacks));
      cards.push(statCard('Input tokens', stats.inputTokens));
      cards.push(statCard('Output tokens', stats.outputTokens));
    }
    el('dash-cards').innerHTML = cards.join('') || '<div class="stat-card">No data</div>';

    const prov = (health && health.providers) || [];
    el('dash-providers').innerHTML = prov.length
      ? '<div class="dash-row head"><div>Platform</div><div>Name</div><div>Chat</div><div>Embed</div></div>' +
        prov.map((p) => '<div class="dash-row"><div>' + escapeHtml(p.platform) + '</div><div>' +
          escapeHtml(p.name) + '</div><div>' + p.models + '</div><div>' + p.embeddingModels + '</div></div>').join('')
      : 'No providers configured.';

    const circuits = (stats && stats.circuits) || [];
    el('dash-circuits').innerHTML = circuits.length
      ? '<div class="dash-row head"><div>Route</div><div>State</div><div>Fail</div><div>Ok</div></div>' +
        circuits.map((c) => '<div class="dash-row"><div>' + escapeHtml(c.route) + '</div><div class="' +
          (c.open ? 'badge-err' : 'badge-ok') + '">' + (c.open ? 'OPEN' : 'closed') + '</div><div>' +
          c.totalFailures + '</div><div>' + c.totalSuccesses + '</div></div>').join('')
      : 'No circuit activity yet.';

    const reqs = (requests && requests.data) || [];
    el('dash-requests').innerHTML = reqs.length
      ? '<div class="dash-row req-row head"><div>Path</div><div class="col-provider">Model</div><div>Status</div><div>ms</div><div class="col-provider">Provider</div></div>' +
        reqs.slice().reverse().map((r) => '<div class="dash-row req-row"><div>' + escapeHtml(r.path) +
          '</div><div class="col-provider">' + escapeHtml(r.model || '-') + '</div><div class="' +
          (r.status < 400 ? 'badge-ok' : 'badge-err') + '">' + r.status + '</div><div>' + r.latency_ms +
          '</div><div class="col-provider">' + escapeHtml(r.provider || '-') + '</div></div>').join('')
      : 'No requests recorded yet.';
  }
  el('refresh-stats').addEventListener('click', loadDashboard);
  el('clear-cache').addEventListener('click', async () => {
    await fetch('/api/cache', { method: 'DELETE', headers: authHeaders() });
    loadDashboard();
  });

  // ── Copy code buttons (delegated) ──
  document.addEventListener('click', (e) => {
    const btn = e.target.closest && e.target.closest('.copy-btn');
    if (!btn) return;
    const block = btn.closest('.code-block');
    const code = block && block.querySelector('code');
    if (!code) return;
    navigator.clipboard.writeText(code.textContent);
    btn.textContent = 'Copied!';
    setTimeout(() => (btn.textContent = 'Copy'), 1500);
  });

  // ── Init ──
  renderSuggestions();
  fetchModels();
  updateWelcome();
  window.__freellmapi = { state, send, setView };
})();
