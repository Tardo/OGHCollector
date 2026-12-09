// Copyright Alexandre D. Díaz
import {registerComponent} from 'mirlo';
import SearchDropdown from './search-dropdown.mjs';
import '@scss/components/module-search.scss';
import {t} from '@app/utils/i18n';
import {withWorkspace} from '@app/utils/workspace';

// Semantic queries hit the server (embedding inference per request), so they
// debounce longer than the local-index search and are best typed as full
// phrases, not prefixes.
const SEMANTIC_DEBOUNCE_MS = 450;

// Descriptions are most of the module list's weight, so they're a separate
// `org/technical_name -> text` list, fetched once per page (shared by the
// palette and an inline search) and only when that field is searched.
let descriptions_promise = null;
function loadDescriptions() {
  descriptions_promise ??= fetch(
    withWorkspace('/common/odoo/module/descriptions'),
  )
    .then(response => response.json())
    .then(data => new Map(Object.entries(data)))
    .catch(() => {
      descriptions_promise = null;
      return new Map();
    });
  return descriptions_promise;
}

class ModuleSearch extends SearchDropdown {
  #el_field = null;
  #el_version = null;
  #semantic_timer = null;
  #semantic_seq = 0;
  #descriptions = null;

  get searchEndpoint() {
    return '/common/odoo/module/list';
  }

  async onWillStart() {
    await super.onWillStart(...arguments);
    this.#el_field = this.queryId('field');
    this.#el_version = this.queryId('version');
    const versions = new Set();
    for (const module of this.getFetchData('records')) {
      for (const version of module.versions) {
        versions.add(version);
      }
    }
    for (const version of [...versions].sort(
      (a, b) => parseFloat(b) - parseFloat(a),
    )) {
      const el_option = document.createElement('option');
      el_option.value = version;
      el_option.textContent = version;
      this.#el_version.appendChild(el_option);
    }
  }

  getEventDefs() {
    return {
      ...super.getEventDefs(),
      field: {mode: 'id', events: {change: this.onChangeFilters}},
      version: {mode: 'id', events: {change: this.onChangeFilters}},
    };
  }

  async onChangeFilters() {
    if (this.#el_field.value === 'description' && this.#descriptions === null) {
      this.#descriptions = await loadDescriptions();
    }
    const field_label = this.#el_field.selectedOptions[0].text.toLowerCase();
    this.queryId('search').placeholder = t(
      'Search module ({0})...',
      field_label,
    );
    this.refreshResults();
  }

  get isSemantic() {
    return this.#el_field.value === 'semantic';
  }

  onInputSearch(ev) {
    if (!this.isSemantic) {
      super.onInputSearch(ev);
      return;
    }
    clearTimeout(this.#semantic_timer);
    const query = ev.target.value.trim();
    if (query === '') {
      this.fillResults();
      return;
    }
    this.#semantic_timer = setTimeout(
      () => this.#semanticSearch(query),
      SEMANTIC_DEBOUNCE_MS,
    );
  }

  refreshResults() {
    if (!this.isSemantic) {
      super.refreshResults();
      return;
    }
    const query = this.queryId('search').value.trim();
    if (query === '') {
      this.fillResults();
    } else {
      this.#semanticSearch(query);
    }
  }

  async #semanticSearch(query) {
    const seq = ++this.#semantic_seq;
    const params = new URLSearchParams({q: query, limit: '50'});
    if (this.#el_version.value !== '') {
      params.set('odoo_version', this.#el_version.value);
    }
    let rows;
    try {
      const response = await fetch(
        withWorkspace(`/v1/semantic-search?${params}`),
      );
      rows = await response.json();
    } catch {
      rows = [];
    }
    if (seq !== this.#semantic_seq) {
      // A newer query resolved (or was typed) meanwhile - drop this response.
      return;
    }
    // The endpoint returns one row per Odoo version, best score first - fold
    // them into one entry per (org, module); later rows of the same module
    // only contribute their version. `semantic` is the snippet
    // createResultItem picks up via the field name.
    const by_module = new Map();
    for (const row of rows) {
      const key = `${row.org_name}/${row.technical_name}`;
      const entry = by_module.get(key);
      if (entry) {
        entry.versions.push(row.odoo_version);
      } else {
        by_module.set(key, {
          technical_name: row.technical_name,
          org_name: row.org_name,
          versions: [row.odoo_version],
          semantic: `${row.name} · ${row.category} · ${Math.round(row.score * 100)}%`,
        });
      }
    }
    this.fillResults([...by_module.values()]);
  }

  // Technical names use underscores, not spaces - only worth folding for
  // that field, everything else (name, description...) is free text.
  normalizeQuery(query) {
    const q = query.toLowerCase();
    return this.#el_field.value === 'technical_name'
      ? q.replaceAll(' ', '_')
      : q;
  }

  recordMatchesFilters(module) {
    const version = this.#el_version.value;
    return version === '' || module.versions.includes(version);
  }

  #fieldValue(module, field) {
    return field === 'description'
      ? this.#descriptions?.get(`${module.org_name}/${module.technical_name}`)
      : module[field];
  }

  searchKey(module) {
    return this.#fieldValue(module, this.#el_field.value) ?? '';
  }

  createResultItem(module) {
    const item_container = document.createElement('li');
    const item = document.createElement('a');
    item.classList.add('item');
    item.href = `/module/${encodeURIComponent(module.org_name)}/${encodeURIComponent(module.technical_name)}`;

    // Names come from repo folders: text, never markup.
    const el_text = document.createElement('div');
    el_text.classList.add('item-text');
    const el_name = document.createElement('div');
    el_name.textContent = module.technical_name;
    const el_info = document.createElement('div');
    el_info.classList.add('info');
    el_info.textContent = `${module.org_name.toUpperCase()}: ${module.versions.join(' - ')}`;
    el_text.append(el_name, el_info);
    const field = this.#el_field.value;
    if (field !== 'technical_name') {
      const snippet = this.#fieldValue(module, field)
        ?.replace(/\s+/g, ' ')
        .trim();
      if (snippet) {
        const el_snippet = document.createElement('div');
        el_snippet.classList.add('snippet');
        el_snippet.textContent =
          snippet.length > 160 ? `${snippet.slice(0, 160)}…` : snippet;
        el_text.appendChild(el_snippet);
      }
    }
    item.appendChild(el_text);

    const el_icon = document.createElement('img');
    el_icon.classList.add('item-icon');
    el_icon.loading = 'lazy';
    el_icon.alt = '';
    // 404s silently for modules without an icon file - just drop the <img>.
    el_icon.onerror = () => el_icon.remove();
    el_icon.src = `/common/odoo/module/${encodeURIComponent(module.org_name)}/${encodeURIComponent(module.technical_name)}/icon`;
    item.appendChild(el_icon);

    item_container.appendChild(item);
    return item_container;
  }
}

registerComponent('module-search', ModuleSearch);
