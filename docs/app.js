/* =========================================================================
   webscour specimen 0.7 / page behaviour
   No dependencies, no build step. Charts read data/benchmarks.json and fall
   back to the inline copy when the page is opened from disk.
   ========================================================================= */

(function () {
  'use strict';

  var $ = function (sel, root) { return (root || document).querySelector(sel); };
  var $$ = function (sel, root) {
    return Array.prototype.slice.call((root || document).querySelectorAll(sel));
  };
  var reduceMotion = !!(window.matchMedia && window.matchMedia('(prefers-reduced-motion: reduce)').matches);

  function esc(value) {
    return String(value == null ? '' : value).replace(/[&<>"']/g, function (ch) {
      return { '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[ch];
    });
  }

  function isNum(value) {
    return typeof value === 'number' && isFinite(value);
  }

  /* -------------------------------------------------------------- theme */
  var themeBtn = $('#theme-toggle');
  var themeMeta = $('#theme-color');
  var THEME_COLORS = { light: '#F5F2EA', dark: '#171614' };

  function currentTheme() {
    return document.documentElement.getAttribute('data-theme') === 'dark' ? 'dark' : 'light';
  }

  function applyTheme(theme) {
    document.documentElement.setAttribute('data-theme', theme);
    if (themeMeta) themeMeta.setAttribute('content', THEME_COLORS[theme]);
    if (themeBtn) {
      themeBtn.setAttribute('aria-pressed', theme === 'dark' ? 'true' : 'false');
      themeBtn.title = theme === 'dark' ? 'Switch to light' : 'Switch to dark';
      var label = $('.theme-text', themeBtn);
      if (label) label.textContent = theme === 'dark' ? 'Dark' : 'Light';
    }
    syncStarTheme();
    try { localStorage.setItem('wsc-theme', theme); } catch (e) {}
  }

  if (themeBtn) {
    themeBtn.addEventListener('click', function () {
      applyTheme(currentTheme() === 'dark' ? 'light' : 'dark');
    });
  }
  applyTheme(currentTheme());

  /* -------------------------------------------------------------- toast and copy */
  var toastEl = $('#toast');
  var toastTimer = null;

  function flash(message) {
    if (!toastEl) return;
    toastEl.textContent = message;
    toastEl.classList.add('is-on');
    if (toastTimer) clearTimeout(toastTimer);
    toastTimer = setTimeout(function () { toastEl.classList.remove('is-on'); }, 1700);
  }

  function markDone(btn) {
    if (!btn || btn.classList.contains('copy-mini')) {
      if (btn) {
        var label = btn.textContent;
        btn.textContent = 'OK';
        setTimeout(function () { btn.textContent = label; }, 1300);
      }
      return;
    }
    if (!btn.getAttribute('data-label')) btn.setAttribute('data-label', btn.textContent);
    btn.textContent = 'Copied';
    btn.classList.add('is-done');
    setTimeout(function () {
      btn.textContent = btn.getAttribute('data-label') || 'Copy';
      btn.classList.remove('is-done');
    }, 1400);
  }

  function fallbackCopy(text, done) {
    var area = document.createElement('textarea');
    area.value = text;
    area.setAttribute('readonly', '');
    area.style.position = 'fixed';
    area.style.left = '-9999px';
    document.body.appendChild(area);
    area.select();
    var ok = false;
    try { ok = document.execCommand('copy'); } catch (e) { ok = false; }
    document.body.removeChild(area);
    done(ok);
  }

  function copyText(text, btn) {
    function done(ok) {
      if (ok) {
        flash('Copied to clipboard');
        markDone(btn);
      } else {
        flash('Copy blocked. Select the text instead.');
      }
    }
    if (navigator.clipboard && navigator.clipboard.writeText) {
      navigator.clipboard.writeText(text).then(function () { done(true); }, function () {
        fallbackCopy(text, done);
      });
    } else {
      fallbackCopy(text, done);
    }
  }

  document.addEventListener('click', function (event) {
    var target = event.target;
    if (!target || !target.closest) return;
    var btn = target.closest('[data-copy], [data-copy-target]');
    if (!btn) return;
    var text = btn.getAttribute('data-copy');
    if (!text) {
      var source = document.getElementById(btn.getAttribute('data-copy-target'));
      if (source) text = source.textContent;
    }
    if (text) copyText(text, btn);
  });

  /* -------------------------------------------------------------- FIG 01 stage */
  var stage = {
    term: $('#stage-term'),
    gif: $('#stage-gif'),
    lines: [],
    timer: null,
    typer: null,
    mode: 'replay',
    available: false,
    userChose: false,
    visible: true,
    ready: false,
    extra: null
  };

  function stageStop() {
    if (stage.timer) { clearTimeout(stage.timer); stage.timer = null; }
    if (stage.typer) { clearInterval(stage.typer); stage.typer = null; }
  }

  function clearCursors() {
    $$('.cursor', stage.term).forEach(function (cur) { cur.parentNode.removeChild(cur); });
  }

  function placePromptCursor() {
    if (!stage.term || stage.extra) return;
    var line = document.createElement('div');
    line.className = 'term-line';
    line.innerHTML = '<span class="term-prompt">$</span> <span class="cursor" aria-hidden="true"></span>';
    stage.term.appendChild(line);
    stage.extra = line;
  }

  function replayStart() {
    if (!stage.term || stage.mode !== 'replay') return;
    stageStop();
    if (stage.extra) { stage.extra.parentNode.removeChild(stage.extra); stage.extra = null; }
    stage.lines.forEach(function (item) {
      item.el.innerHTML = item.html;
      item.el.classList.remove('is-shown');
      item.el.classList.add('is-hidden');
    });

    if (reduceMotion) {
      stage.lines.forEach(function (item) { item.el.classList.remove('is-hidden'); item.el.classList.add('is-shown'); });
      placePromptCursor();
      return;
    }

    var index = 0;

    function next() {
      if (index >= stage.lines.length) {
        placePromptCursor();
        stage.timer = setTimeout(replayStart, 3800);
        return;
      }
      var item = stage.lines[index];
      var prompt = item.el.querySelector('.term-prompt');
      if (prompt) {
        typeCommand(item, function () {
          index += 1;
          stage.timer = setTimeout(next, 360);
        });
      } else {
        clearCursors();
        item.el.classList.remove('is-hidden');
        item.el.classList.add('is-shown');
        index += 1;
        stage.timer = setTimeout(next, item.el.classList.contains('term-row') ? 150 : 240);
      }
    }

    stage.timer = setTimeout(next, 260);
  }

  function typeCommand(item, done) {
    clearCursors();
    var promptHtml = '<span class="term-prompt">$</span>';
    var text = item.el.textContent.replace(/^\s*\$\s?/, '');
    item.el.innerHTML = promptHtml + ' <span class="typed"></span><span class="cursor" aria-hidden="true"></span>';
    item.el.classList.remove('is-hidden');
    item.el.classList.add('is-shown');
    var typed = $('.typed', item.el);
    var count = 0;
    stage.typer = setInterval(function () {
      count += 1;
      typed.textContent = text.slice(0, count);
      if (count >= text.length) {
        clearInterval(stage.typer);
        stage.typer = null;
        item.el.innerHTML = item.html;
        if (item.el.querySelector('.term-prompt')) {
          var cur = document.createElement('span');
          cur.className = 'cursor';
          cur.setAttribute('aria-hidden', 'true');
          item.el.appendChild(cur);
        }
        done();
      }
    }, 24);
  }

  function setStageMode(mode) {
    if (!stage.term) return;
    if (mode === 'gif' && !stage.available) mode = 'replay';
    stage.mode = mode;
    $$('[data-stage-mode]').forEach(function (btn) {
      var on = btn.getAttribute('data-stage-mode') === mode;
      btn.classList.toggle('is-on', on);
      btn.setAttribute('aria-pressed', on ? 'true' : 'false');
    });
    if (stage.gif) stage.gif.hidden = mode !== 'gif';
    stage.term.hidden = mode === 'gif';
    if (mode === 'gif') {
      stageStop();
    } else {
      replayStart();
    }
  }

  if (stage.term) {
    stage.lines = $$('.term-line', stage.term).map(function (el) {
      return { el: el, html: el.innerHTML };
    });

    $$('[data-stage-mode]').forEach(function (btn) {
      btn.addEventListener('click', function () {
        stage.userChose = true;
        setStageMode(btn.getAttribute('data-stage-mode'));
      });
    });

    if (stage.gif) {
      var gifSrc = 'assets/agent-demo-dark.gif';
      var probe = new Image();
      probe.onload = function () {
        stage.available = true;
        stage.gif.src = gifSrc;
        var gifBtn = $('[data-stage-mode="gif"]');
        if (gifBtn) {
          gifBtn.disabled = false;
          gifBtn.title = 'Play the recorded GIF';
        }
        if (!stage.userChose && stage.visible) setStageMode('gif');
      };
      probe.onerror = function () {
        stage.available = false;
        if (stage.mode === 'gif') setStageMode('replay');
      };
      probe.src = gifSrc;
    }

    if ('IntersectionObserver' in window) {
      var stageObserver = new IntersectionObserver(function (entries) {
        var wasVisible = stage.visible;
        stage.visible = entries[0].isIntersecting;
        if (!stage.visible) {
          stageStop();
        } else if (!wasVisible && stage.ready && stage.mode === 'replay') {
          replayStart();
        }
      }, { threshold: 0.12 });
      stageObserver.observe(stage.term);
    }

    stage.ready = true;
    replayStart();
  }

  /* -------------------------------------------------------------- FIG 02 scenarios */
  var SCENARIOS = [
    {
      id: 'docs',
      label: 'Docs: tokio select',
      cmd: 'wsc search "tokio select biased" --limit 5 --broad',
      nodes: [
        '"tokio select biased"',
        'short / 3 terms',
        'searxng + github + hn',
        'versioned docs 3 -> 1',
        'hybrid v2 / host cap 2'
      ],
      fired: [
        ['QuestionBand', 'short, 3 terms'],
        ['Clone collapse', '3 -> 1'],
        ['Bare-root filter', '2 dropped'],
        ['Host diversity', 'cap 2 / host']
      ],
      dormant: [
        ['Intent augment', 'no match'],
        ['Fusion', 'broad only'],
        ['Thin-answer fallback', 'not needed']
      ],
      rows: [
        { title: 'tokio::select! macro', url: 'https://docs.rs/tokio/latest/tokio/macro.select.html', tags: ['searxng', 'docs.rs'] },
        { title: 'Selecting in Tokio', url: 'https://tokio.rs/tokio/tutorial/select', tags: ['searxng'] },
        { title: 'tokio-rs/tokio: tokio/src/macros/select.rs', url: 'https://github.com/tokio-rs/tokio/blob/master/tokio/src/macros/select.rs', tags: ['github'] },
        { title: 'Hacker News: submissions from tokio.rs', url: 'https://news.ycombinator.com/from?site=tokio.rs', tags: ['hn'] },
        { title: 'Shared state in Tokio', url: 'https://tokio.rs/tokio/tutorial/shared-state', tags: ['searxng'] }
      ],
      foot: ['3 requests', '5 rows', '1.6 s', '$0.00', '0 keys']
    },
    {
      id: 'frames',
      label: 'Multi-hop: FRAMES',
      cmd: 'wsc search "which canadian city was the company behind the blackberry founded in, and which university did its co-founder attend" --limit 4',
      nodes: [
        '18-term question',
        'long / 18 terms',
        'searxng / no intent word',
        'no versions or DOIs',
        'consensus kept / 3 wiki'
      ],
      fired: [
        ['QuestionBand', 'long, 18 terms'],
        ['Stopword strip', 'applied'],
        ['Upstream consensus', 'kept'],
        ['Host diversity', '3 wiki rows'],
        ['Bare-root filter', '1 dropped']
      ],
      dormant: [
        ['Intent augment', 'no match'],
        ['Clone collapse', 'nothing to merge'],
        ['Fusion', 'single path']
      ],
      rows: [
        { title: 'BlackBerry Limited - Wikipedia', url: 'https://en.wikipedia.org/wiki/BlackBerry_Limited', tags: ['searxng', 'naver'] },
        { title: 'Research In Motion - Wikipedia', url: 'https://en.wikipedia.org/wiki/Research_In_Motion', tags: ['searxng'] },
        { title: 'Mike Lazaridis - Wikipedia', url: 'https://en.wikipedia.org/wiki/Mike_Lazaridis', tags: ['searxng', 'yahoo'] },
        { title: 'About the University of Waterloo', url: 'https://uwaterloo.ca/about', tags: ['mwmbl'] }
      ],
      foot: ['2 requests', '4 rows', '2.4 s', '$0.00', '0 keys']
    },
    {
      id: 'rfc',
      label: 'Standards: RFC 9438',
      cmd: 'wsc search "cubic congestion control rfc" --limit 4',
      nodes: [
        '"cubic congestion control rfc"',
        'short / 4 terms',
        'searxng + intent: rfc',
        'no versions or DOIs',
        'datatracker first'
      ],
      fired: [
        ['Intent augment', 'rfc datatracker'],
        ['QuestionBand', 'short, 4 terms'],
        ['Thin-answer fallback', 'not needed']
      ],
      dormant: [
        ['Clone collapse', 'nothing to merge'],
        ['Fusion', 'single path'],
        ['Stopword strip', 'nothing to strip']
      ],
      rows: [
        { title: 'RFC 9438: CUBIC for Fast and Long-Distance Networks', url: 'https://datatracker.ietf.org/doc/rfc9438/', tags: ['rfc'] },
        { title: 'RFC 9438, plain text', url: 'https://www.rfc-editor.org/rfc/rfc9438.html', tags: ['rfc'] },
        { title: 'CUBIC TCP - Wikipedia', url: 'https://en.wikipedia.org/wiki/CUBIC_TCP', tags: ['searxng'] },
        { title: 'RFC 5681: TCP Congestion Control', url: 'https://datatracker.ietf.org/doc/rfc5681/', tags: ['rfc'] }
      ],
      foot: ['2 requests', '4 rows', '0.9 s', '$0.00', '0 keys']
    },
    {
      id: 'research',
      label: 'Research fusion: arXiv + GitHub',
      cmd: 'wsc search "low-rank adaptation original paper" --source research',
      nodes: [
        '"low-rank adaptation original paper"',
        'medium / 5 terms, meta stripped',
        'arxiv + openalex + crossref + github',
        'v1..v3 -> 1 / 2 DOIs -> 1',
        'merged draw / 3 rows'
      ],
      fired: [
        ['Fusion', '4 sources parallel'],
        ['Version collapse', 'v1..v3 -> 1'],
        ['DOI merge', '2 -> 1'],
        ['Fails open', 'per source']
      ],
      dormant: [
        ['Bare-root filter', 'not a web path'],
        ['Intent augment', 'source explicit'],
        ['Thin-answer fallback', 'fusion only']
      ],
      rows: [
        { title: 'LoRA: Low-Rank Adaptation of Large Language Models', url: 'https://arxiv.org/abs/2106.09685', tags: ['arxiv', 'openalex', 'crossref'] },
        { title: 'microsoft/LoRA: low-rank adaptation of large language models', url: 'https://github.com/microsoft/LoRA', tags: ['github'] },
        { title: 'huggingface/peft: parameter-efficient fine-tuning', url: 'https://github.com/huggingface/peft', tags: ['github'] }
      ],
      foot: ['4 requests parallel', '3 rows', '2.1 s', '$0.00', '0 keys']
    }
  ];

  var scenarioTimers = [];

  function scenarioClear() {
    scenarioTimers.forEach(function (t) { clearTimeout(t); });
    scenarioTimers = [];
  }

  function renderRuleList(el, rules, state) {
    if (!el) return;
    el.innerHTML = rules.map(function (rule) {
      return '<li class="rule is-' + state + '">' +
        '<span class="rule-mark" aria-hidden="true"></span>' +
        '<span class="rule-text">' + esc(rule[0]) + '</span>' +
        '<span class="rule-effect">' + esc(rule[1]) + '</span>' +
        '</li>';
    }).join('');
  }

  function renderScenarioRows(rows) {
    return rows.map(function (row, i) {
      return '<li class="out-row">' +
        '<span class="out-no">' + (i + 1) + '.</span>' +
        '<div>' +
        '<a class="out-title" href="' + esc(row.url) + '" rel="noopener">' + esc(row.title) + '</a>' +
        '<span class="out-url">' + esc(row.url) + '</span>' +
        '<span class="out-tags">' + row.tags.map(function (tag) {
          return '<span class="out-tag">' + esc(tag) + '</span>';
        }).join('') + '</span>' +
        '</div></li>';
    }).join('');
  }

  function activateScenario(id, immediate) {
    var scenario = null;
    SCENARIOS.forEach(function (sc) { if (sc.id === id) scenario = sc; });
    if (!scenario) scenario = SCENARIOS[0];

    scenarioClear();
    $$('[data-scenario]').forEach(function (btn) {
      var on = btn.getAttribute('data-scenario') === scenario.id;
      btn.classList.toggle('is-on', on);
      btn.setAttribute('aria-pressed', on ? 'true' : 'false');
    });

    var nodes = $$('.pipe-node');
    nodes.forEach(function (node, i) {
      node.classList.remove('is-live', 'is-done');
      var detail = $('.node-detail', node);
      if (detail && scenario.nodes[i]) detail.textContent = scenario.nodes[i];
    });

    renderRuleList($('#rule-list'), scenario.fired, 'fired');
    renderRuleList($('#rule-dormant'), scenario.dormant, 'dormant');
    var count = $('#rule-count');
    if (count) count.textContent = scenario.fired.length + ' fired';

    var cmd = $('#scenario-cmd');
    if (cmd) cmd.textContent = scenario.cmd;

    var list = $('#scenario-rows');
    if (list) list.innerHTML = renderScenarioRows(scenario.rows);

    var foot = $('#scenario-foot');
    if (foot) {
      foot.innerHTML = scenario.foot.map(function (part, i) {
        return '<span class="' + (part.charAt(0) === '$' ? 'ok' : '') + '">' + esc(part) + '</span>';
      }).join('');
    }

    var status = $('#scenario-status');
    if (status) status.textContent = scenario.label + ': ' + scenario.fired.length + ' rules fired.';

    if (immediate || reduceMotion) {
      nodes.forEach(function (node) { node.classList.add('is-done'); });
      return;
    }

    nodes.forEach(function (node, i) {
      scenarioTimers.push(setTimeout(function () {
        nodes.forEach(function (other) { other.classList.remove('is-live'); });
        node.classList.add('is-live');
        if (i > 0) nodes[i - 1].classList.add('is-done');
      }, 150 + i * 190));
    });
    scenarioTimers.push(setTimeout(function () {
      nodes.forEach(function (node) {
        node.classList.remove('is-live');
        node.classList.add('is-done');
      });
    }, 150 + nodes.length * 190));
  }

  var scenarioBar = $('#scenario-bar');
  if (scenarioBar) {
    SCENARIOS.forEach(function (sc, i) {
      var btn = document.createElement('button');
      btn.type = 'button';
      btn.className = 'sc-btn' + (i === 0 ? ' is-on' : '');
      btn.setAttribute('data-scenario', sc.id);
      btn.setAttribute('aria-pressed', i === 0 ? 'true' : 'false');
      btn.textContent = sc.label;
      scenarioBar.appendChild(btn);
    });
    scenarioBar.addEventListener('click', function (event) {
      var btn = event.target.closest ? event.target.closest('[data-scenario]') : null;
      if (btn) activateScenario(btn.getAttribute('data-scenario'));
    });
    activateScenario(SCENARIOS[0].id, true);
  }

  /* -------------------------------------------------------------- source catalog */
  var GROUPS = [
    { id: 'all', label: 'All' },
    { id: 'web', label: 'Web & Fusion' },
    { id: 'docs', label: 'Docs & Code' },
    { id: 'academic', label: 'Academic' },
    { id: 'packages', label: 'Packages & News' }
  ];

  var GROUP_LABEL = {
    web: 'Web & Fusion',
    docs: 'Docs & Code',
    academic: 'Academic',
    packages: 'Packages & News'
  };

  var SOURCES = [
    { flag: 'web', g: 'web', service: 'SearXNG, then Mwmbl, Purili, DDG, Bing', note: 'every row tagged with the engines that produced it', cmd: 'wsc search "ureq rust http client" --limit 3' },
    { flag: 'research', g: 'web', service: 'arXiv + OpenAlex + Crossref + GitHub', note: 'collapses versions and DOIs, keeps every provenance', cmd: 'wsc search "low-rank adaptation" --source research' },
    { flag: 'code', g: 'web', service: 'GitHub + Stack Overflow + Hacker News', note: 'developer bundle, fails open per source', cmd: 'wsc search "tokio select biased" --source code' },
    { flag: 'discourse:<base>', g: 'web', service: 'any Discourse forum, /search.json', note: 'pass the base URL of the instance', cmd: 'wsc search "tensorrt int8" --source discourse:https://forums.developer.nvidia.com' },
    { flag: 'rss:<feed-url>', g: 'web', service: 'any RSS or Atom feed', note: 'pass the feed URL, date kept when present', cmd: 'wsc search "release" --source rss:https://blog.rust-lang.org/feed.xml' },
    { flag: 'devto', g: 'web', service: 'dev.to', note: 'tags and reaction counts', cmd: 'wsc search "sqlite wasm" --source devto' },
    { flag: 'wayback', g: 'web', service: 'Wayback Machine', note: 'the closest capture', cmd: 'wsc search "bell labs" --source wayback' },

    { flag: 'github', g: 'docs', service: 'api.github.com repositories and issues', note: 'unauthenticated, 10 requests/min, budget printed', cmd: 'wsc search "ratatui table" --source github' },
    { flag: 'so', g: 'docs', service: 'Stack Exchange API, site=stackoverflow', note: 'answered and open, tags', cmd: 'wsc search "rust borrow checker" --source so' },
    { flag: 'hn', g: 'docs', service: 'hn.algolia.com', note: 'story points and comment counts', cmd: 'wsc search "sqlite wasm" --source hn' },
    { flag: 'mdn', g: 'docs', service: 'MDN Web Docs', note: 'intent source for css, html, dom, flexbox', cmd: 'wsc search "css grid gap" --source mdn' },
    { flag: 'archwiki', g: 'docs', service: 'ArchWiki MediaWiki search', note: 'intent source for systemd, pacman, wireguard', cmd: 'wsc search "systemd journalctl" --source archwiki' },
    { flag: 'man', g: 'docs', service: 'Mankier manpage index', note: 'name(section) shape', cmd: 'wsc search "ss" --source man' },
    { flag: 'rfc', g: 'docs', service: 'IETF Datatracker', note: 'title and abstract; intent source for tcp, tls, quic', cmd: 'wsc search "cubic congestion control" --source rfc' },

    { flag: 'arxiv', g: 'academic', service: 'export.arxiv.org Atom', note: 'meta words dropped from the query', cmd: 'wsc search "vision transformer" --source arxiv' },
    { flag: 'arxiv-api', g: 'academic', service: 'alias of arxiv', note: 'same parser, second name', cmd: 'wsc search "flash attention" --source arxiv-api' },
    { flag: 'openalex', g: 'academic', service: 'api.openalex.org', note: 'title, DOI, abstract', cmd: 'wsc search "retrieval augmented generation" --source openalex' },
    { flag: 'crossref', g: 'academic', service: 'api.crossref.org', note: 'DOI metadata, merges with arXiv rows', cmd: 'wsc search "attention is all you need" --source crossref' },
    { flag: 'europepmc', g: 'academic', service: 'europepmc.org', note: 'life sciences literature', cmd: 'wsc search "crispr off-target" --source europepmc' },
    { flag: 'pubmed', g: 'academic', service: 'NCBI E-utilities', note: 'biomedical index', cmd: 'wsc search "glp-1 receptor agonist" --source pubmed' },
    { flag: 'wikipedia', g: 'academic', service: 'MediaWiki API', note: 'search snippet, tags stripped; narrow factual intent', cmd: 'wsc search "bell labs" --source wikipedia' },
    { flag: 'wikidata', g: 'academic', service: 'www.wikidata.org wbsearchentities', note: 'entity Q-id, label and one-line description', cmd: 'wsc search "ada lovelace" --source wikidata' },
    { flag: 'hf', g: 'academic', service: 'Hugging Face Hub', note: 'models, not spaces or datasets', cmd: 'wsc search "sentence-transformers" --source hf' },

    { flag: 'pypi', g: 'packages', service: 'pypi.org', note: 'name, version, summary', cmd: 'wsc search "httpx" --source pypi' },
    { flag: 'npm', g: 'packages', service: 'registry.npmjs.org', note: 'name, version, summary', cmd: 'wsc search "vitest" --source npm' },
    { flag: 'crates', g: 'packages', service: 'crates.io', note: 'name, version, summary', cmd: 'wsc search "roxmltree" --source crates' },
    { flag: 'googlenews', g: 'packages', service: 'Google News RSS', note: 'publication date; also the --fresh set', cmd: 'wsc search "rust release" --source googlenews' },
    { flag: 'bbc', g: 'packages', service: 'BBC News feed', note: 'publication date; also the --fresh set', cmd: 'wsc search "climate" --source bbc' }
  ];

  var catalogGroup = 'all';

  function countFor(group) {
    if (group === 'all') return SOURCES.length;
    return SOURCES.filter(function (source) { return source.g === group; }).length;
  }

  function renderPills() {
    var wrap = $('#catalog-pills');
    if (!wrap) return;
    wrap.innerHTML = GROUPS.map(function (group) {
      var on = group.id === catalogGroup;
      return '<button class="pill' + (on ? ' is-on' : '') + '" type="button" data-group="' + group.id +
        '" aria-pressed="' + (on ? 'true' : 'false') + '">' + esc(group.label) +
        ' <span class="n">' + countFor(group.id) + '</span></button>';
    }).join('');
  }

  function renderCatalogRows() {
    var body = $('#catalog-body');
    if (!body) return;
    var rows = SOURCES.filter(function (source) {
      return catalogGroup === 'all' || source.g === catalogGroup;
    });
    body.innerHTML = rows.map(function (source) {
      return '<tr>' +
        '<td><code class="src-flag">' + esc(source.flag) + '</code></td>' +
        '<td><span class="src-service">' + esc(source.service) + '</span>' +
        '<span class="src-note">' + esc(source.note) + '</span></td>' +
        '<td><span class="src-group">' + esc(GROUP_LABEL[source.g]) + '</span></td>' +
        '<td><div class="src-example">' +
        '<button class="cmd-inline" type="button" data-copy="' + esc(source.cmd) + '" title="Copy this command">' +
        esc(source.cmd) + '</button>' +
        '<button class="copy-mini" type="button" data-copy="' + esc(source.cmd) + '" aria-label="Copy command">Copy</button>' +
        '</div></td>' +
        '</tr>';
    }).join('');
    var count = $('#catalog-count');
    if (count) count.textContent = rows.length + (rows.length === 1 ? ' name' : ' names');
  }

  var pills = $('#catalog-pills');
  if (pills) {
    pills.addEventListener('click', function (event) {
      var btn = event.target.closest ? event.target.closest('[data-group]') : null;
      if (!btn) return;
      catalogGroup = btn.getAttribute('data-group');
      $$('[data-group]', pills).forEach(function (pillBtn) {
        var on = pillBtn.getAttribute('data-group') === catalogGroup;
        pillBtn.classList.toggle('is-on', on);
        pillBtn.setAttribute('aria-pressed', on ? 'true' : 'false');
      });
      renderCatalogRows();
    });
    renderPills();
    renderCatalogRows();
  }

  /* -------------------------------------------------------------- benchmark data */
  var benchData = null;

  function loadBenchmarks() {
    var inline = document.getElementById('bench-fallback');
    var fallback = null;
    if (inline) {
      try { fallback = JSON.parse(inline.textContent); } catch (e) { fallback = null; }
    }
    function use(data, offline) {
      benchData = data;
      try {
        renderKPIs(data);
        renderBench(data);
        renderMethod(data);
      } catch (err) {
        if (window.console && console.error) console.error('benchmark render failed', err);
      }
      if (offline) {
        var note = $('#bench-source-note');
        if (note) note.textContent = 'Opened from disk: charts read the bundled copy of data/benchmarks.json.';
        var stamp = $('#data-stamp');
        if (stamp) stamp.textContent = 'bundled copy';
      }
    }
    // A page opened from disk cannot fetch a sibling file: the browser refuses the
    // request before it starts. Skip it and read the inline copy instead, so the
    // console stays clean in both deployments.
    if (!window.fetch || location.protocol === 'file:') { use(fallback, true); return; }
    fetch('data/benchmarks.json', { cache: 'no-store' })
      .then(function (res) {
        if (!res.ok) throw new Error('HTTP ' + res.status);
        return res.json();
      })
      .then(function (data) { use(data, false); })
      .catch(function () {
        if (fallback) use(fallback, true);
      });
  }

  function decimalsFor(unit) {
    if (unit === 'ms') return 0;
    if (unit === '$') return 2;
    return 1;
  }

  function fmtAbs(value, unit) {
    var d = decimalsFor(unit);
    var text = value.toFixed(d);
    return unit === '$' ? '$' + text : text;
  }

  function fmtDelta(value, unit) {
    var d = decimalsFor(unit);
    var mag = Math.abs(value);
    var suffix = unit === '%' ? 'pp' : unit === 'ms' ? 'ms' : '';
    var text = mag.toFixed(d);
    if (mag < 0.5 * Math.pow(10, -d)) return text + suffix;
    return (value > 0 ? '+' : '-') + text + suffix;
  }

  function fmtTick(value) {
    if (value === 0) return '0';
    if (Math.abs(value) >= 1000) return String(Math.round(value));
    if (Math.abs(value) >= 10) return String(Math.round(value));
    return String(Math.round(value * 100) / 100);
  }

  function seriesValue(suite, seriesId, metricId) {
    var bag = suite.values[seriesId] || {};
    return isNum(bag[metricId]) ? bag[metricId] : null;
  }

  function legend(data) {
    return '<div class="legend">' + data.series.map(function (series) {
      return '<span class="legend-item"><span class="swatch" style="background:var(--s-' + esc(series.id) + ')"></span>' +
        esc(series.label) + '</span>';
    }).join('') + '</div>';
  }

  function barRow(data, row, series, index) {
    var value = row.values[series.id];
    var has = isNum(value);
    var pct = has ? Math.max(0, Math.min(100, (value / row.max) * 100)) : 0;
    var fill = has
      ? '<span class="fill is-' + esc(series.id) + '" data-w="' + pct.toFixed(2) + '"></span>'
      : '';
    var valueCell = has
      ? '<span class="v">' + fmtAbs(value, row.unit) + '</span>'
      : '<span class="v is-na">n/r</span>';

    var deltaPrev = '<span class="d"></span>';
    var deltaBase = '<span class="d"></span>';
    if (has && index >= 2) {
      var prev = row.values[data.series[1].id];
      if (isNum(prev)) {
        var diff = value - prev;
        var good = row.better === 'lower' ? diff < 0 : diff > 0;
        deltaPrev = '<span class="d' + (good ? ' is-good' : '') + '">' + fmtDelta(diff, row.unit) + '</span>';
      }
    }
    if (has && index >= 1) {
      var base = row.values[data.series[0].id];
      if (isNum(base)) {
        var diffBase = value - base;
        var goodBase = row.better === 'lower' ? diffBase < 0 : diffBase > 0;
        deltaBase = '<span class="d' + (goodBase ? ' is-good' : '') + '">' + fmtDelta(diffBase, row.unit) + '</span>';
      }
    }

    return '<div class="bar-row">' +
      '<span class="series">' + esc(series.short) + '</span>' +
      '<span class="track">' + fill + '</span>' +
      valueCell + deltaPrev + deltaBase +
      '</div>';
  }

  function axisRow(max) {
    var ticks = [0, max / 4, max / 2, (max / 4) * 3, max];
    return '<div class="axis"><span></span><div class="axis-scale">' +
      ticks.map(function (tick) { return '<span>' + fmtTick(tick) + '</span>'; }).join('') +
      '</div></div>';
  }

  function chartBlock(data, config) {
    var out = '<div class="chart">';
    out += '<div class="bar-row is-head"><span>Series</span><span></span><span>Value</span>' +
      '<span>vs ' + esc(data.series[1].short) + '</span>' +
      '<span>vs ' + esc(data.series[0].short) + '</span></div>';
    config.rows.forEach(function (row) {
      out += '<div class="metric">';
      out += '<div class="metric-head"><span class="metric-name">' + esc(row.label) + '</span>';
      if (row.tag) {
        out += '<span class="metric-tag' + (row.tagSignal ? ' is-signal' : '') + '">' + esc(row.tag) + '</span>';
      }
      out += '</div>';
      data.series.forEach(function (series, index) {
        out += barRow(data, row, series, index);
      });
      out += '</div>';
    });
    out += axisRow(config.max);
    if (config.note) out += '<p class="chart-note">' + esc(config.note) + '</p>';
    out += '</div>';
    return out;
  }

  function ledger(data, suite) {
    var head = '<tr><th scope="col">Series</th>' + suite.metrics.map(function (metric) {
      return '<th scope="col">' + esc(metric.label) + '</th>';
    }).join('') + '<th scope="col">Status</th></tr>';
    var body = data.series.map(function (series) {
      var cells = suite.metrics.map(function (metric) {
        var value = seriesValue(suite, series.id, metric.id);
        return '<td>' + (isNum(value) ? fmtAbs(value, metric.unit) : '<span class="na">n/r</span>') + '</td>';
      }).join('');
      var chip = '<span class="status-chip' + (series.status === 'seed' ? ' is-seed' : '') + '">' + esc(series.status) + '</span>';
      return '<tr' + (series.id === data.series[data.series.length - 1].id ? ' class="is-focus"' : '') + '>' +
        '<td>' + esc(series.label) + '</td>' + cells + '<td>' + chip + '</td></tr>';
    }).join('');
    return '<div class="table-scroll"><table class="ledger"><caption>Exact values / ' + esc(suite.split) + '</caption>' +
      '<thead>' + head + '</thead><tbody>' + body + '</tbody></table></div>';
  }

  function renderSuite(data, id, letter) {
    var suite = data.suites[id];
    if (!suite) return '';
    var max = 100;
    var rows = suite.metrics.map(function (metric) {
      var values = {};
      data.series.forEach(function (series) {
        values[series.id] = seriesValue(suite, series.id, metric.id);
      });
      if (isNum(metric.max)) max = metric.max;
      return {
        label: metric.label,
        values: values,
        max: metric.max || 100,
        unit: metric.unit || '%',
        better: metric.better || 'higher'
      };
    });
    return '<section class="suite">' +
      '<div class="suite-head"><p class="suite-name"><span class="idx">' + esc(letter) + '</span>' + esc(suite.name) + '</p>' +
      '<p class="suite-meta">' + esc(suite.split) + '</p></div>' +
      '<p class="suite-protocol">' + esc(suite.protocol) + '</p>' +
      legend(data) +
      chartBlock(data, {
        rows: rows,
        max: max,
        note: 'Values are percent. n/r means the suite was not run for that series; no bar is drawn.'
      }) +
      ledger(data, suite) +
      '</section>';
  }

  function renderInternal(data) {
    var suite = data.suites.internal;
    if (!suite) return '';
    var last = data.series[data.series.length - 1].id;
    return '<section class="plate">' +
      '<div class="plate-head"><p class="suite-name"><span class="idx">D</span>' + esc(suite.name) + '</p>' +
      '<p class="suite-meta">' + esc(suite.split) + '</p></div>' +
      '<p class="suite-protocol">' + esc(suite.protocol) + '</p>' +
      '<div class="plate-stats">' + suite.metrics.map(function (metric) {
        var value = seriesValue(suite, last, metric.id);
        var has = isNum(value);
        return '<div><p class="stat-value">' + (has ? fmtAbs(value, metric.unit) : 'n/r') +
          (has ? '<span class="stat-unit">%</span>' : '') + '</p>' +
          '<p class="stat-label">' + esc(metric.label) + ' / ' + esc(data.series[data.series.length - 1].label) + '</p></div>';
      }).join('') + '</div></section>';
  }

  function renderObcode(data) {
    var suite = data.suites.obcode;
    if (!suite) return '';
    var head = '<tr><th scope="col">Series</th><th scope="col">URL@5</th><th scope="col">Bare %</th>' +
      '<th scope="col">Foreign %</th><th scope="col">p50 ms</th></tr>';
    var body = data.series.map(function (series) {
      var bag = suite.values[series.id] || {};
      var cells = ['url5', 'bare', 'foreign', 'p50_ms'].map(function (key) {
        return '<td>' + (isNum(bag[key]) ? fmtAbs(bag[key], key === 'url5' || key === 'bare' || key === 'foreign' ? '%' : 'ms') : '<span class="na">n/r</span>') + '</td>';
      }).join('');
      return '<tr><td>' + esc(series.label) + '</td>' + cells + '</tr>';
    }).join('');
    return '<section class="plate"><div class="plate-head">' +
      '<p class="suite-name"><span class="idx">E</span>' + esc(suite.name) + '</p>' +
      '<p class="suite-meta">' + esc(suite.split) + '</p></div>' +
      '<p class="suite-protocol">' + esc(suite.protocol) + '</p>' +
      '<div class="table-scroll"><table class="ledger"><caption>Single-shot ticket retrieval</caption>' +
      '<thead>' + head + '</thead><tbody>' + body + '</tbody></table></div></section>';
  }

  function noiseData(data) {
    var ids = ['simpleqa', 'frames', 'obnews', 'obcode'];
    var lastShort = data.series[data.series.length - 1].short;
    var bareRows = [];
    var latencyRows = [];
    ids.forEach(function (id) {
      var suite = data.suites[id];
      if (!suite) return;
      var bare = {};
      var latency = {};
      data.series.forEach(function (series) {
        bare[series.id] = seriesValue(suite, series.id, 'bare');
        latency[series.id] = seriesValue(suite, series.id, 'p50_ms');
      });
      var lastBare = bare[data.series[data.series.length - 1].id];
      bareRows.push({
        label: suite.name,
        tag: isNum(lastBare) ? fmtAbs(lastBare, '%') + '% bare' : lastShort + ' n/r',
        tagSignal: isNum(lastBare) && lastBare === 0,
        values: bare,
        max: 8,
        unit: '%',
        better: 'lower'
      });
      var lastLatency = latency[data.series[data.series.length - 1].id];
      latencyRows.push({
        label: suite.name,
        tag: isNum(lastLatency) ? null : lastShort + ' not run',
        values: latency,
        max: 6000,
        unit: 'ms',
        better: 'lower'
      });
    });

    var foreignHead = '<tr><th scope="col">Suite</th>' + data.series.map(function (series) {
      return '<th scope="col">' + esc(series.short) + '</th>';
    }).join('') + '</tr>';
    var foreignBody = ids.map(function (id) {
      var suite = data.suites[id];
      if (!suite) return '';
      var cells = data.series.map(function (series) {
        var value = seriesValue(suite, series.id, 'foreign');
        return '<td>' + (isNum(value) ? fmtAbs(value, '%') : '<span class="na">n/r</span>') + '</td>';
      }).join('');
      return '<tr><td>' + esc(suite.name) + '</td>' + cells + '</tr>';
    }).join('');

    return '<section class="suite">' +
      '<div class="suite-head"><p class="suite-name"><span class="idx">F</span>Bare-root share</p>' +
      '<p class="suite-meta">share of returned rows that are homepages</p></div>' +
      legend(data) +
      chartBlock(data, {
        rows: bareRows,
        max: 8,
        note: 'Axis 0 to 8 percent. ' + lastShort + ' hits 0.0% bare-root noise across SimpleQA, FRAMES and OB-Company-News (0.33% on OB-Code single-shot).'
      }) +
      '<div class="table-scroll"><table class="ledger"><caption>Foreign-script share, percent</caption><thead>' + foreignHead +
      '</thead><tbody>' + foreignBody + '</tbody></table></div>' +
      '</section>' +
      '<section class="suite">' +
      '<div class="suite-head"><p class="suite-name"><span class="idx">G</span>p50 latency</p>' +
      '<p class="suite-meta">cold, paced, one residential IP</p></div>' +
      legend(data) +
      chartBlock(data, {
        rows: latencyRows,
        max: 6000,
        note: 'Milliseconds, median p50 of each cold --no-cache run with 1.1s pacing over a local SearXNG.'
      }) +
      '</section>';
  }

  function renderCost(data) {
    var suite = data.suites.obnews;
    var series = data.series;
    var last = series[series.length - 1].id;
    var ours = suite.values[last];
    var raw = suite.values[series[0].id];
    var commercial = data.commercial;
    var rows = commercial.rows.map(function (row) {
      return '<tr><td>' + esc(row.name) + '</td><td>' + fmtAbs(row.ar1, '%') + '</td><td>' +
        fmtAbs(row.ar5, '%') + '</td><td>$' + row.usd_per_1k.toFixed(2) + '</td></tr>';
    }).join('');
    var range = commercial.range;
    return '<div class="cost">' +
      '<div>' +
      '<div class="cost-big">$0.00<span>/ 1k queries</span></div>' +
      '<p class="cost-copy">Every suite on this page. No key, no credits, no plan. The recurring cost is the machine you already run.</p>' +
      '<table class="cost-table"><thead><tr><th>Strict AR, OB-News</th><th>AR@1</th><th>AR@5</th><th>$/1k</th></tr></thead><tbody>' +
      '<tr class="is-ours"><td>' + esc(series[series.length - 1].label) + '</td><td>' + fmtAbs(ours.ar1, '%') +
      '</td><td>' + fmtAbs(ours.ar5, '%') + '</td><td>$0.00</td></tr>' +
      '<tr><td>raw SearXNG</td><td>' + fmtAbs(raw.ar1, '%') + '</td><td>' + fmtAbs(raw.ar5, '%') +
      '</td><td>$0.00</td></tr>' +
      '</tbody></table>' +
      '<p class="cost-note">Strict substring AR@k on title and snippet. No LLM extraction, no judge, no pass over the page body.</p>' +
      '</div>' +
      '<div>' +
      '<p class="panel-label">Commercial APIs, as published</p>' +
      '<table class="cost-table"><thead><tr><th>' + esc(commercial.source) + '</th><th>AR@1</th><th>AR@5</th><th>$/1k</th></tr></thead><tbody>' +
      rows + '</tbody></table>' +
      '<p class="cost-note">Board range: AR@1 ' + fmtAbs(range.ar1_min, '%') + ' to ' + fmtAbs(range.ar1_max, '%') +
      ', AR@5 ' + fmtAbs(range.ar5_min, '%') + ' to ' + fmtAbs(range.ar5_max, '%') +
      ', $' + range.usd_per_1k_min.toFixed(2) + ' to $' + range.usd_per_1k_max.toFixed(2) + ' per 1k. ' +
      esc(commercial.protocol) + '</p>' +
      '</div>' +
      '</div>';
  }

  /* The What moved panel: release groups from data.release, so every number on
     it is traceable to release.groups in data/benchmarks.json. The old
     series-difference cards stay as the fallback for a data file without it. */

  function moveAbs(value, unit) {
    if (unit === 's') return value.toFixed(2) + ' s';
    if (unit === '$') return '$' + value.toFixed(2);
    return value.toFixed(1) + '%';
  }

  function moveDelta(from, to, unit, given) {
    var diff = isNum(given) ? given : to - from;
    var digits = unit === 's' ? 2 : 1;
    var suffix = unit === '%' ? 'pp' : unit === 's' ? ' s' : '';
    var mark = diff > 0 ? '+' : diff < 0 ? '-' : '';
    return mark + Math.abs(diff).toFixed(digits) + suffix;
  }

  function renderReleaseGroups(data, wrap) {
    var release = data.release;
    if (!release || !release.groups) return false;
    var cost = isNum(release.cost_per_1k) ? '$' + release.cost_per_1k.toFixed(2) + ' / 1k' : '';
    wrap.innerHTML = release.groups.map(function (group) {
      var rows = (group.rows || []).map(function (row) {
        if (!isNum(row.from) || !isNum(row.to)) return '';
        var diff = isNum(row.delta) ? row.delta : row.to - row.from;
        var good = row.better === 'lower' ? diff < 0 : diff > 0;
        return '<li class="move-row">' +
          '<span class="move-metric">' + esc(row.metric) + '</span>' +
          '<span class="move-from">' + moveAbs(row.from, row.unit) + '</span>' +
          '<span class="move-arrow" aria-hidden="true">to</span>' +
          '<span class="move-to">' + moveAbs(row.to, row.unit) + '</span>' +
          '<span class="move-delta' + (good ? '' : ' is-down') + '">' +
          moveDelta(row.from, row.to, row.unit, row.delta) + '</span>' +
          '</li>';
      }).join('');
      var extra = isNum(group.overhead_ms)
        ? '<p class="move-extra">' + group.overhead_ms + ' ms median overhead' + (cost ? ' / ' + cost : '') + '</p>'
        : '';
      return '<li class="move">' +
        '<p class="move-label">' + esc(group.label) + '</p>' +
        (group.scope ? '<p class="move-scope">' + esc(group.scope) + '</p>' : '') +
        '<ul class="move-rows">' + rows + '</ul>' +
        extra +
        (group.note ? '<p class="move-note">' + esc(group.note) + '</p>' : '') +
        '</li>';
    }).join('');
    return true;
  }

  function renderSeriesMoves(data, wrap) {
    var picks = [
      { suite: 'simpleqa', metric: 'url1', label: 'SimpleQA / URL@1' },
      { suite: 'frames', metric: 'url5', label: 'FRAMES / URL@5' },
      { suite: 'obnews', metric: 'ar1', label: 'OB-News / AR@1' }
    ];
    var last = data.series[data.series.length - 1].id;
    var mid = data.series[1].id;
    var base = data.series[0].id;
    wrap.innerHTML = picks.map(function (pick) {
      var suite = data.suites[pick.suite];
      if (!suite) return '';
      var to = seriesValue(suite, last, pick.metric);
      var from = seriesValue(suite, mid, pick.metric);
      var raw = seriesValue(suite, base, pick.metric);
      if (!isNum(to) || !isNum(from)) return '';
      var down = to < from;
      return '<li class="move"><p class="move-label">' + esc(pick.label) + '</p>' +
        '<p class="move-line"><span class="move-from">' + fmtAbs(from, '%') + '</span>' +
        '<span class="move-arrow" aria-hidden="true">to</span>' +
        '<span class="move-to">' + fmtAbs(to, '%') + '</span></p>' +
        '<p class="move-delta' + (down ? ' is-down' : '') + '">' +
        fmtDelta(to - from, '%') + ' vs ' + esc(data.series[1].short) + ' / ' +
        (isNum(raw) ? fmtDelta(to - raw, '%') + ' vs raw' : 'no raw baseline') +
        '</p></li>';
    }).join('');
  }

  function renderMoves(data) {
    var wrap = $('#moves');
    if (!wrap) return;
    if (renderReleaseGroups(data, wrap)) return;
    renderSeriesMoves(data, wrap);
  }

  function renderMethod(data) {
    var strict = $('#strict-list');
    if (strict && data.methodology && data.methodology.strictness) {
      strict.innerHTML = data.methodology.strictness.map(function (line) {
        return '<li>' + esc(line) + '</li>';
      }).join('');
    }

    var table = $('#method-table');
    if (table) {
      var ids = Object.keys(data.suites);
      var head = '<tr><th scope="col">Suite</th><th scope="col">Split</th><th scope="col">Series run</th></tr>';
      var body = ids.map(function (id) {
        var suite = data.suites[id];
        var measured = data.series.filter(function (series) {
          return suite.metrics.some(function (metric) { return isNum(seriesValue(suite, series.id, metric.id)); });
        }).map(function (series) { return series.short; });
        return '<tr><td>' + esc(suite.name) + '</td><td>' + esc(suite.split) + '</td><td>' +
          esc(measured.join(', ') || 'none') + '</td></tr>';
      }).join('');
      table.innerHTML = '<table class="method-table"><caption class="sr-only">Suites and series measured</caption>' +
        '<thead>' + head + '</thead><tbody>' + body + '</tbody></table>';
    }

    var cmd = $('#method-cmd');
    if (cmd && data.methodology && data.methodology.commands) {
      cmd.textContent = data.methodology.commands.join('\n');
    }
  }

  function animateFills(root) {
    if (!root) return;
    $$('.fill', root).forEach(function (fill) {
      var value = parseFloat(fill.getAttribute('data-w'));
      if (!isFinite(value)) return;
      var target = value > 0 ? value + '%' : '2px';
      fill.style.width = '0';
      if (reduceMotion) {
        fill.style.width = target;
        return;
      }
      requestAnimationFrame(function () {
        requestAnimationFrame(function () { fill.style.width = target; });
      });
    });
  }

  function renderBench(data) {
    var blind = $('#charts-blind');
    if (blind) {
      blind.innerHTML = renderSuite(data, 'simpleqa', 'A') + renderSuite(data, 'frames', 'B');
      animateFills(blind);
    }
    var factual = $('#charts-factual');
    if (factual) {
      factual.innerHTML = renderSuite(data, 'obnews', 'C');
      animateFills(factual);
    }
    var internal = $('#plate-internal');
    if (internal) internal.innerHTML = renderInternal(data);
    var obcode = $('#table-obcode');
    if (obcode) obcode.innerHTML = renderObcode(data);
    var noise = $('#charts-noise');
    if (noise) {
      noise.innerHTML = noiseData(data);
      animateFills(noise);
    }
    var cost = $('#cost-block');
    if (cost) cost.innerHTML = renderCost(data);
    renderMoves(data);
  }

  function renderKPIs(data) {
    var last = data.series[data.series.length - 1].id;
    $$('[data-kpi]').forEach(function (el) {
      var parts = el.getAttribute('data-kpi').split('.');
      var suite = data.suites[parts[0]];
      if (!suite) return;
      var value = seriesValue(suite, last, parts[1]);
      el.textContent = isNum(value) ? fmtAbs(value, '%') : 'n/r';
    });
    $$('[data-kpi-delta]').forEach(function (el) {
      var parts = el.getAttribute('data-kpi-delta').split('.');
      var suite = data.suites[parts[0]];
      if (!suite) return;
      var value = seriesValue(suite, last, parts[1]);
      var base = seriesValue(suite, data.series[0].id, parts[1]);
      if (isNum(value) && isNum(base)) {
        el.textContent = fmtDelta(value - base, '%') + ' vs raw';
      }
    });
  }

  /* -------------------------------------------------------------- tabs */
  var tabs = $$('.tab');
  if (tabs.length) {
    var selectTab = function (tab) {
      tabs.forEach(function (other) {
        var on = other === tab;
        other.classList.toggle('is-on', on);
        other.setAttribute('aria-selected', on ? 'true' : 'false');
        other.tabIndex = on ? 0 : -1;
        var panel = document.getElementById(other.getAttribute('aria-controls'));
        if (panel) panel.hidden = !on;
      });
      var activePanel = document.getElementById(tab.getAttribute('aria-controls'));
      if (activePanel) animateFills(activePanel);
    };

    tabs.forEach(function (tab) {
      tab.addEventListener('click', function () { selectTab(tab); });
    });

    var tablist = $('.tabs');
    if (tablist) {
      tablist.addEventListener('keydown', function (event) {
        var index = tabs.indexOf(document.activeElement);
        if (index === -1) return;
        var next = null;
        if (event.key === 'ArrowRight') next = (index + 1) % tabs.length;
        else if (event.key === 'ArrowLeft') next = (index - 1 + tabs.length) % tabs.length;
        else if (event.key === 'Home') next = 0;
        else if (event.key === 'End') next = tabs.length - 1;
        if (next === null) return;
        event.preventDefault();
        tabs[next].focus();
        selectTab(tabs[next]);
      });
    }
  }

  /* -------------------------------------------------------------- FIG 04 fallback */
  var starPlate = $('.star-plate');
  var starImg = $('#star-img');

  function syncStarTheme() {
    if (!starImg) return;
    var wanted = starImg.getAttribute(currentTheme() === 'dark' ? 'data-dark' : 'data-light');
    if (wanted && starImg.getAttribute('src') !== wanted) {
      starImg.setAttribute('src', wanted);
    }
  }

  if (starPlate && starImg) {
    syncStarTheme();
    starImg.addEventListener('error', function () { starPlate.classList.add('is-failed'); });
    starImg.addEventListener('load', function () { starPlate.classList.remove('is-failed'); });
    if (starImg.complete && starImg.naturalWidth === 0) starPlate.classList.add('is-failed');
  }

  /* -------------------------------------------------------------- scroll spy */
  if ('IntersectionObserver' in window) {
    var links = $$('.nav a');
    var byId = {};
    links.forEach(function (link) {
      var id = (link.getAttribute('href') || '').replace('#', '');
      if (id) byId[id] = link;
    });
    var spy = new IntersectionObserver(function (entries) {
      entries.forEach(function (entry) {
        if (!entry.isIntersecting) return;
        links.forEach(function (link) { link.classList.remove('is-current'); });
        var link = byId[entry.target.id];
        if (link) link.classList.add('is-current');
      });
    }, { rootMargin: '-25% 0px -65% 0px', threshold: 0 });
    Object.keys(byId).forEach(function (id) {
      var section = document.getElementById(id);
      if (section) spy.observe(section);
    });
  }

  /* -------------------------------------------------------------- go */
  loadBenchmarks();
})();
