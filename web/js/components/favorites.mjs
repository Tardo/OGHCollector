// Copyright 2026 Alexandre D. Díaz
import {withWorkspace} from '@app/utils/workspace';
import {Component, registerComponent, HTTP_METHOD} from 'mirlo';
import '@scss/pages/favorites.scss';
import {
  deletePack,
  encodePackForShare,
  getFavorites,
  getPacks,
  removeFavorite,
  removeFromPack,
  createPack,
  updatePack,
} from '@app/utils/favorites-store';
import {exportPackZip} from '@app/utils/pack-export';
import {createModuleTileLink} from '@app/utils/module-tile';
import {parseModuleList, wildcardNames} from '@app/utils/module-list';
import {isYamlFile} from '@app/utils/drag-panel-processing';
import {filterTerm} from '@app/utils/table-filter';
import {t} from '@app/utils/i18n';

function createModuleTile(mod, onRemove, odoo_version) {
  const tile = document.createElement('div');
  tile.className = mod.org
    ? 'module-tile'
    : 'module-tile module-tile-unindexed';
  tile.appendChild(
    createModuleTileLink(
      mod,
      mod.name || mod.technical_name,
      mod.org
        ? `${mod.org} · ${mod.technical_name}`
        : t('not indexed for Odoo {0}', odoo_version),
    ),
  );

  const remove_btn = document.createElement('button');
  remove_btn.type = 'button';
  remove_btn.className = 'module-tile-remove';
  remove_btn.title = t('Remove {0}', mod.name || mod.technical_name);
  remove_btn.setAttribute(
    'aria-label',
    t('Remove {0}', mod.name || mod.technical_name),
  );
  remove_btn.classList.add('material-icons');
  remove_btn.textContent = 'close';
  remove_btn.addEventListener('click', () => onRemove(mod));
  tile.appendChild(remove_btn);

  return tile;
}

// Light DOM (disableShadow): the page's Bootstrap classes and favorites.scss
// apply as is. Favorites and packs live in localStorage (favorites-store).
class Favorites extends Component {
  // Packs created before the odoo_version field existed fall back to the first
  // known version; every pack card shares this list.
  #odoo_versions = [];
  // The pack the dialog edits, null for a new one.
  #editing = null;
  // Pack id -> its modules are shown; the others follow the default of renderPacks.
  #opened = new Map();

  onSetup() {
    Component.disableShadow();
    Component.useStateBinds({
      favorites: {id: 'stat_favorites'},
      packs: {id: 'stat_packs'},
      pack_modules: {id: 'stat_pack_modules'},
    });
    Component.useEvents({
      new_pack_btn: {mode: 'id', events: {click: () => this.openPackDialog()}},
      packs_search: {mode: 'id', events: {input: this.renderPacks}},
      pack_dialog_form: {mode: 'id', events: {submit: this.onSubmitPack}},
      pack_dialog_load: {
        mode: 'id',
        events: {click: () => this.queryId('pack_dialog_file').click()},
      },
      pack_dialog_file: {mode: 'id', events: {change: this.onLoadFile}},
      pack_dialog_cancel: {
        mode: 'id',
        events: {click: () => this.queryId('pack_dialog').close()},
      },
    });
    Component.useFetchData({
      odoo_versions: {
        endpoint: withWorkspace('/common/odoo/versions'),
        method: HTTP_METHOD.GET,
        cache_name: 'odoo_versions',
      },
    });
  }

  // The lists work without the versions: a failed fetch only logs.
  async onWillStart() {
    try {
      await super.onWillStart(...arguments);
    } catch (err) {
      console.error('Failed to load Odoo versions:', err);
    }
    this.#odoo_versions = this.getFetchData('odoo_versions') || [];
  }

  onStart() {
    super.onStart();
    const version_select = this.queryId('pack_dialog_version');
    for (const {value} of this.#odoo_versions) {
      version_select.add(new Option(value));
    }
    const section = this.queryId('packs_section');
    for (const el of [section, this.queryId('pack_dialog')]) {
      el.addEventListener('dragover', ev => this.#onDragOver(ev));
      el.addEventListener('drop', ev => this.#onDrop(ev));
    }
    section.addEventListener('dragleave', ev => {
      if (!section.contains(ev.relatedTarget)) this.#markDropTarget();
    });
    this.renderFavorites();
    this.renderPacks();
    this.renderStats();
    // From the landing page and the migration plan: straight to a new one.
    if (new URLSearchParams(window.location.search).has('new')) {
      this.openPackDialog();
    }
  }

  openPackDialog(pack = null) {
    this.#editing = pack;
    this.queryId('pack_dialog_title').textContent = pack
      ? t('Edit "{0}"', pack.name)
      : t('New pack');
    this.queryId('pack_dialog_name').value = pack?.name ?? '';
    this.queryId('pack_dialog_version').value = pack?.odoo_version ?? '';
    this.queryId('pack_dialog_modules').value = (pack?.modules ?? [])
      .map(m => m.technical_name)
      .join('\n');
    this.queryId('pack_dialog_error').textContent = '';
    this.queryId('pack_dialog').showModal();
  }

  #onDragOver(ev) {
    ev.preventDefault();
    this.#markDropTarget(ev.target.closest('.pack-card'));
  }

  #markDropTarget(card = null) {
    for (const el of this.queryId('packs_list').children) {
      el.classList.toggle('is-drop-target', el === card);
    }
  }

  // An addons.yaml dropped on a pack replaces its modules; on the dialog it goes
  // in the text box; anywhere else in the section it starts a new pack.
  async #onDrop(ev) {
    ev.preventDefault();
    this.#markDropTarget();
    const [file] = ev.dataTransfer.files;
    if (!file) return;
    if (!isYamlFile(file)) {
      window.alert(t('That is not a .yaml or .yml file.'));
      return;
    }
    const card = ev.target.closest('.pack-card');
    const text = await file.text();
    const pack = getPacks().find(p => p.id === card?.dataset.packId);
    if (pack?.odoo_version) {
      await this.#updateFromYaml(pack, text);
      return;
    }
    if (!this.queryId('pack_dialog').open) this.openPackDialog(pack);
    this.queryId('pack_dialog_modules').value = text;
  }

  async #updateFromYaml(pack, text) {
    try {
      const {names, wildcards} = parseModuleList(text);
      if (!names.length && !Object.keys(wildcards).length) {
        throw new Error(t('No modules found in the file.'));
      }
      const before = new Set(pack.modules.map(m => m.technical_name));
      const added = names.filter(name => !before.has(name)).length;
      const removed = [...before].filter(name => !names.includes(name)).length;
      const question = t(
        'Update "{0}" with this file? {1} modules added, {2} removed.',
        pack.name,
        added,
        removed,
      );
      if (!window.confirm(question)) return;
      const modules = await this.#resolveModules(
        names,
        pack.odoo_version,
        pack,
      );
      updatePack(pack.id, {modules, wildcards});
      this.renderPacks();
      this.renderStats();
    } catch (err) {
      window.alert(t('Could not save it: {0}', err.message));
    }
  }

  // Into the text box, to be read (parseModuleList) like something pasted.
  async onLoadFile(ev) {
    const [file] = ev.target.files;
    if (!file) return;
    this.queryId('pack_dialog_modules').value = await file.text();
    // The same file can be loaded again after editing it.
    ev.target.value = '';
  }

  async onSubmitPack(ev) {
    ev.preventDefault();
    const plan = ev.submitter?.value === 'plan';
    const error = this.queryId('pack_dialog_error');
    const name = this.queryId('pack_dialog_name').value.trim();
    const odoo_version = this.queryId('pack_dialog_version').value;
    const text = this.queryId('pack_dialog_modules').value;
    let list;
    try {
      list = parseModuleList(text);
    } catch (err) {
      error.textContent = t('That addons.yaml is not valid: {0}', err.message);
      return;
    }
    const {names} = list;
    // A plain list says nothing of the wildcards the pack had.
    const wildcards = text.includes(':')
      ? list.wildcards
      : (this.#editing?.wildcards ?? {});
    if (plan && !names.length) {
      error.textContent = t('Add at least one module to plan its migration.');
      return;
    }
    error.textContent = '';
    const buttons = ev.target.querySelectorAll('button');
    buttons.forEach(btn => (btn.disabled = true));
    try {
      const modules = await this.#resolveModules(
        names,
        odoo_version,
        this.#editing,
      );
      const values = {name, odoo_version, modules, wildcards};
      let id = this.#editing?.id;
      if (id) {
        updatePack(id, values);
      } else {
        id = createPack(name, odoo_version, modules, wildcards).id;
      }
      this.queryId('pack_dialog').close();
      if (plan) {
        window.location.href = `/doodba/migration?pack=${encodeURIComponent(id)}`;
        return;
      }
      this.renderPacks();
      this.renderStats();
    } catch (err) {
      // Still open, with what was typed.
      error.textContent = t('Could not save it: {0}', err.message);
    } finally {
      buttons.forEach(btn => (btn.disabled = false));
    }
  }

  // Names -> pack modules: the ones the edited pack already had at that
  // version stay as they are, the rest get the organization that has them.
  async #resolveModules(names, odoo_version, pack) {
    const same_version = pack?.odoo_version === odoo_version;
    const kept = (same_version ? pack.modules : []).filter(
      m => m.org && names.includes(m.technical_name),
    );
    const known = new Set(kept.map(m => m.technical_name));
    const asked = names.filter(name => !known.has(name));
    if (!asked.length) return kept;
    const form_data = new FormData();
    form_data.append('odoo_version', odoo_version);
    asked.forEach(name => form_data.append('modules', name));
    const res = await fetch('/doodba/converter/addons', {
      method: 'POST',
      body: form_data,
    });
    if (!res.ok) throw new Error(await res.text());
    const orgs = new Map(
      (await res.json()).map(m => [m.technical_name, m.organization]),
    );
    return kept.concat(
      asked.map(technical_name => ({
        org: orgs.get(technical_name) ?? '',
        technical_name,
      })),
    );
  }

  renderStats() {
    const packs = getPacks();
    this.mirlo.state.favorites = getFavorites().length;
    this.mirlo.state.packs = packs.length;
    this.mirlo.state.pack_modules = packs.reduce(
      (sum, pack) => sum + pack.modules.length,
      0,
    );
  }

  renderFavorites() {
    const list = this.queryId('favorites_list');
    const empty = this.queryId('favorites_empty');
    const favorites = getFavorites();
    list.textContent = '';
    empty.classList.toggle('d-none', favorites.length > 0);
    for (const mod of favorites) {
      list.appendChild(
        createModuleTile(mod, removed => {
          removeFavorite(removed);
          this.renderFavorites();
          this.renderStats();
        }),
      );
    }
  }

  createPackCard(pack, is_open) {
    const card = document.createElement('div');
    card.className = 'card pack-card';
    card.dataset.packId = pack.id;

    const header = document.createElement('div');
    header.className =
      'card-header d-flex flex-wrap align-items-center justify-content-between gap-3';

    const title = document.createElement('button');
    title.type = 'button';
    title.className = 'pack-card-title fw-semibold';
    title.setAttribute('aria-expanded', String(is_open));
    title.addEventListener('click', () => {
      this.#opened.set(pack.id, !is_open);
      this.renderPacks();
      this.query(
        `[data-pack-id="${CSS.escape(pack.id)}"] .pack-card-title`,
      )?.focus();
    });
    const title_icon = document.createElement('span');
    title_icon.className = 'pack-card-icon material-icons';
    title_icon.setAttribute('aria-hidden', 'true');
    title_icon.textContent = is_open ? 'expand_less' : 'expand_more';
    title.appendChild(title_icon);
    const title_name = document.createElement('span');
    title_name.className = 'pack-card-name';
    title_name.textContent = pack.name;
    title.appendChild(title_name);
    const count = document.createElement('span');
    count.className = 'badge text-bg-secondary';
    count.textContent = pack.modules.length;
    title.appendChild(count);
    const unindexed = pack.modules.filter(mod => !mod.org).length;
    // Packs created before this field existed have no odoo_version - fall
    // back to the first known version rather than leaving Export broken.
    const version = pack.odoo_version || this.#odoo_versions[0]?.value;
    if (version) {
      const version_badge = document.createElement('span');
      version_badge.className = 'badge text-bg-light border';
      version_badge.title = t('Odoo version this pack was built for');
      version_badge.textContent = version;
      title.appendChild(version_badge);
    }
    if (unindexed) {
      const unindexed_badge = document.createElement('span');
      unindexed_badge.className =
        'badge bg-warning-subtle text-warning-emphasis border border-warning-subtle';
      unindexed_badge.title = t(
        'This site has no data for them at Odoo {0}: private, renamed or misspelled. They are left out of the analysis.',
        version,
      );
      unindexed_badge.textContent = t('{0} not indexed', unindexed);
      title.appendChild(unindexed_badge);
    }
    header.appendChild(title);

    const actions = document.createElement('div');
    actions.className = 'd-flex flex-wrap align-items-center gap-2';

    if (pack.modules.length > 0 && pack.odoo_version) {
      const plan_link = document.createElement('a');
      plan_link.className = 'btn btn-sm btn-primary';
      plan_link.href = `/doodba/migration?pack=${encodeURIComponent(pack.id)}`;
      plan_link.textContent = t('Plan migration');
      actions.appendChild(plan_link);
    }

    if (pack.modules.length > 0 && version) {
      const export_btn = document.createElement('button');
      export_btn.type = 'button';
      export_btn.className = 'btn btn-sm btn-outline-primary';
      export_btn.textContent = t('Export');
      export_btn.title = t(
        "Export for Odoo {0} — open the pack's share link to convert it to another version first",
        version,
      );
      export_btn.addEventListener('click', () => {
        export_btn.disabled = true;
        exportPackZip(pack, version).finally(() => {
          export_btn.disabled = false;
        });
      });
      actions.appendChild(export_btn);
    }

    if (pack.modules.length > 0) {
      const share_btn = document.createElement('button');
      share_btn.type = 'button';
      share_btn.className = 'btn btn-sm btn-outline-primary';
      share_btn.textContent = t('Share');
      share_btn.title = t('Open a shareable link (and QR code) for this pack');
      share_btn.addEventListener('click', () => {
        window.open(
          `/pack?d=${encodePackForShare(pack)}`,
          '_blank',
          'noopener',
        );
      });
      actions.appendChild(share_btn);
    }

    // Edit/delete are infrequent - tuck them behind a kebab menu so the
    // header doesn't read as a wall of buttons next to Export/Share.
    const more_wrap = document.createElement('div');
    more_wrap.className = 'dropdown';
    const more_btn = document.createElement('button');
    more_btn.type = 'button';
    more_btn.className = 'btn btn-sm btn-outline-secondary pack-card-more';
    more_btn.setAttribute('data-bs-toggle', 'dropdown');
    more_btn.setAttribute('aria-expanded', 'false');
    more_btn.title = t('More actions');
    more_btn.innerHTML = `<span class="material-icons" aria-hidden="true">more_vert</span><span class="visually-hidden">${t('More actions')}</span>`;
    more_wrap.appendChild(more_btn);

    const menu = document.createElement('ul');
    menu.className = 'dropdown-menu dropdown-menu-end';

    const edit_item = document.createElement('li');
    const edit_btn = document.createElement('button');
    edit_btn.type = 'button';
    edit_btn.className = 'dropdown-item';
    edit_btn.textContent = t('Edit');
    edit_btn.addEventListener('click', () => this.openPackDialog(pack));
    edit_item.appendChild(edit_btn);
    menu.appendChild(edit_item);

    if (pack.modules.length > 0 && pack.odoo_version) {
      const deps_item = document.createElement('li');
      const deps_link = document.createElement('a');
      deps_link.className = 'dropdown-item';
      deps_link.href = `/doodba/dependency-resolver?pack=${encodeURIComponent(pack.id)}`;
      deps_link.textContent = t('Resolve dependencies');
      deps_item.appendChild(deps_link);
      menu.appendChild(deps_item);
    }

    const delete_item = document.createElement('li');
    const delete_btn = document.createElement('button');
    delete_btn.type = 'button';
    delete_btn.className = 'dropdown-item text-danger';
    delete_btn.textContent = t('Delete pack');
    delete_btn.addEventListener('click', () => {
      if (!window.confirm(t('Delete pack "{0}"?', pack.name))) {
        return;
      }
      deletePack(pack.id);
      this.renderPacks();
      this.renderStats();
    });
    delete_item.appendChild(delete_btn);
    menu.appendChild(delete_item);

    more_wrap.appendChild(menu);
    actions.appendChild(more_wrap);

    header.appendChild(actions);
    card.appendChild(header);

    // Closed: no tiles, hundreds of packs may hold thousands of modules.
    if (!is_open) {
      return card;
    }

    const body = document.createElement('div');
    body.className = 'card-body';
    if (pack.modules.length === 0) {
      const none = document.createElement('p');
      none.className = 'text-body-secondary mb-0';
      none.textContent = t('No modules in this pack yet.');
      body.appendChild(none);
    } else {
      body.className += ' module-tile-grid';
      // Not indexed first: they are the ones to look at.
      const sorted = pack.modules.toSorted(
        (a, b) => Boolean(a.org) - Boolean(b.org),
      );
      for (const mod of sorted) {
        body.appendChild(
          createModuleTile(
            mod,
            removed => {
              removeFromPack(pack.id, removed);
              this.renderPacks();
              this.renderStats();
            },
            version,
          ),
        );
      }
    }
    card.appendChild(body);
    const wildcards = wildcardNames(pack.wildcards);
    if (wildcards.length) {
      const note = document.createElement('p');
      note.className = 'text-body-secondary small px-3 pb-3 mb-0';
      note.textContent = t(
        'Taken whole in the addons.yaml, so their modules are not listed: {0}',
        wildcards.join(', '),
      );
      card.appendChild(note);
    }

    return card;
  }

  renderPacks() {
    const container = this.queryId('packs_list');
    const packs = getPacks();
    const search = this.queryId('packs_search');
    // Few packs: nothing to search, and all open.
    const few = packs.length <= 3;
    search.hidden = few;
    const term = few ? '' : filterTerm(search);
    const found = packs.filter(pack =>
      `${pack.name} ${pack.odoo_version}`.toLowerCase().includes(term),
    );
    this.queryId('packs_empty').classList.toggle('d-none', packs.length > 0);
    this.queryId('packs_no_match').hidden = !packs.length || found.length > 0;
    container.replaceChildren(
      ...found.map(pack =>
        this.createPackCard(pack, this.#opened.get(pack.id) ?? few),
      ),
    );
  }
}

registerComponent('favorites', Favorites);
