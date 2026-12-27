// Copyright 2026 Alexandre D. Díaz
import {withWorkspace} from '@app/utils/workspace';
import {Component, registerComponent, getService, HTTP_METHOD} from 'mirlo';
import * as yaml from 'js-yaml';
import JSZip from 'jszip';
import {
  setDragPanelProcessing,
  showDragPanelError,
  isYamlFile,
} from '@app/utils/drag-panel-processing';
import '@scss/components/doodba-migration-plan.scss';
import {getPacks} from '@app/utils/favorites-store';
import {t} from '@app/utils/i18n';

class DoodbaMigrationPlan extends Component {
  #el_search_select_from = null;
  #el_search_select_to = null;
  #el_drag_panel = null;
  #el_result = null;
  #el_save = null;
  #el_packs = null;
  #steps = [];
  // Planning a project or an environment: changing "To" plans it again.
  #replans = false;
  // Repositories taken whole ("*"): their modules aren't named, so not planned.
  #whole_repos = [];

  onSetup() {
    Component.useEvents({
      doodba_migration_plan_drag_panel: {
        mode: 'id',
        events: {
          dragenter: this.onDragEnter,
          dragover: this.onDragOver,
          dragleave: this.onDragLeave,
          drop: this.onDrop,
          click: this.onClick,
        },
      },
      doodba_migration_plan_save: {
        mode: 'id',
        events: {
          click: this.onClickSave,
        },
      },
    });
    Component.useFetchData({
      odoo_versions: {
        endpoint: withWorkspace('/common/odoo/versions'),
        method: HTTP_METHOD.GET,
      },
    });
  }

  async onWillStart() {
    await super.onWillStart(...arguments);
    this.#el_search_select_from = this.queryId(
      'doodba_migration_plan_search_select_from',
    );
    this.#el_search_select_to = this.queryId(
      'doodba_migration_plan_search_select_to',
    );
    this.#el_drag_panel = this.queryId('doodba_migration_plan_drag_panel');
    this.#el_result = this.queryId('doodba_migration_plan_result');
    this.#el_save = this.queryId('doodba_migration_plan_save');
    this.#el_packs = this.queryId('doodba_migration_plan_packs');
  }

  async onStart() {
    super.onStart();
    this.#fillOdooVersionsSearchOptions();
    const params = new URLSearchParams(window.location.search);
    const project = params.get('project');
    const pack_id = params.get('pack');
    if (project) {
      // Arriving from a Doodba project page: plan with that project's addons.
      const [org, repo, from_ver] = project.split('/');
      const path = project.split('/').map(encodeURIComponent).join('/');
      await this.#planSource(
        `${org}/${repo}`,
        from_ver,
        params.get('to'),
        () => getService('requests').getJSON(`/project/${path}/addons`),
        t('Could not load the project addons.'),
      );
      return;
    }
    const packs = getPacks().filter(p => p.odoo_version && p.modules.length);
    this.#fillPacks(packs);
    const pack = packs.find(p => p.id === pack_id);
    if (pack) {
      const modules = [...new Set(pack.modules.map(m => m.technical_name))];
      await this.#planSource(
        pack.name,
        pack.odoo_version,
        params.get('to'),
        () => ({modules, whole_repos: []}),
        t('Could not plan this environment.'),
      );
    } else if (pack_id) {
      showDragPanelError(
        this.#el_drag_panel,
        t('That environment is not saved in this browser.'),
      );
    }
  }

  #fillPacks(packs) {
    this.queryId('doodba_migration_plan_packs_empty').hidden = packs.length > 0;
    this.queryId('doodba_migration_plan_packs_list').replaceChildren(
      ...packs.map(pack => {
        const link = document.createElement('a');
        link.href = `/doodba/migration?pack=${encodeURIComponent(pack.id)}`;
        link.addEventListener('click', () => {
          const to_ver = encodeURIComponent(this.#el_search_select_to.value);
          link.href = `/doodba/migration?pack=${encodeURIComponent(pack.id)}&to=${to_ver}`;
        });
        const name = document.createElement('strong');
        name.textContent = pack.name;
        const about = document.createElement('span');
        about.textContent = `Odoo ${pack.odoo_version} · ${t('{0} modules', pack.modules.length)}`;
        link.append(name, about);
        const item = document.createElement('li');
        item.appendChild(link);
        return item;
      }),
    );
  }

  // Plans what `load` gives, now and whenever "To" changes.
  async #planSource(name, from_ver, to_ver, load, error) {
    // "name 11.0": the source is the project or environment, not just a version.
    this.#el_search_select_from.replaceChildren(
      new Option(`${name} ${from_ver}`, from_ver),
    );
    if (to_ver) this.#el_search_select_to.value = to_ver;
    this.#replans = true;
    const plan = async () => {
      // Back to the loading panel while (re)planning.
      this.#el_packs.style.display = 'none';
      this.#el_result.style.display = 'none';
      this.#el_save.style.display = 'none';
      this.#el_drag_panel.style.display = '';
      this.#el_search_select_to.disabled = true;
      setDragPanelProcessing(this.#el_drag_panel, true);
      try {
        const {modules, whole_repos} = await load();
        this.#whole_repos = whole_repos;
        await this.#plan(modules);
      } catch (_err) {
        showDragPanelError(this.#el_drag_panel, error);
        this.#el_search_select_to.disabled = false;
      }
    };
    this.#el_search_select_to.addEventListener('change', plan);
    await plan();
  }

  onDragEnter(ev) {
    ev.preventDefault();
    this.#el_drag_panel.classList.add('drag-over');
  }

  onDragOver(ev) {
    ev.preventDefault();
  }

  onDragLeave(ev) {
    ev.preventDefault();
    this.#el_drag_panel.classList.remove('drag-over');
  }

  async onClickSave() {
    const zip = new JSZip();
    for (const step of this.#steps) {
      const folder = zip.folder(step.version);
      folder.file('addons.yaml', this.#makeAddonsYaml(step));
      if (this.#hasReposYamlEntries(step)) {
        folder.file('repos.yaml', this.#makeReposYaml(step));
      }
    }
    const zip_bin = await zip.generateAsync({type: 'blob'});
    const elem = window.document.createElement('a');
    const objURL = window.URL.createObjectURL(zip_bin);
    elem.href = objURL;
    elem.download = 'doodba_migration_plan.zip';
    document.body?.appendChild(elem);
    elem.click();
    document.body?.removeChild(elem);
    URL.revokeObjectURL(objURL);
  }

  // OCA/odoo repos are assumed already known to doodba's base repos.yaml, so
  // they only need an entry here when there's a PR to merge; anything from
  // another org is unknown to that base config and always needs one.
  #isStandardOrg(organization) {
    return organization === 'OCA' || organization === 'odoo';
  }

  #hasReposYamlEntries(step) {
    return (
      step.pending.length > 0 ||
      step.missing.some(m => !this.#isStandardOrg(m.organization)) ||
      step.merged.some(m => !this.#isStandardOrg(m.organization))
    );
  }

  #makeAddonsYaml(step) {
    const grouped = {};
    for (const {technical_name, repository_name} of step.merged) {
      if (!grouped[repository_name]) {
        grouped[repository_name] = [];
      }
      grouped[repository_name].push(technical_name);
    }
    for (const {technical_name, repository_name} of step.pending) {
      if (!grouped[repository_name]) {
        grouped[repository_name] = [];
      }
      grouped[repository_name].push(technical_name);
    }
    if (step.missing.length > 0) {
      grouped._MISSING_ = step.missing.map(m => m.technical_name);
    }
    if (step.unknown.length > 0) {
      grouped._UNKNOWN_ = [...step.unknown];
    }
    const sorted = Object.keys(grouped)
      .sort()
      .reduce((acc, key) => {
        acc[key] = grouped[key].sort();
        return acc;
      }, {});
    const notes = step.renamed.map(
      r =>
        `# replaced: ${r.technical_name}: ${r.merged ? 'merged into' : 'renamed to'} ${r.into} in ${r.odoo_version}\n`,
    );
    return notes.join('') + yaml.dump(sorted, {indent: 2});
  }

  #makeReposYaml(step) {
    const repos = {};
    for (const pr of step.pending) {
      if (!repos[pr.repository_name]) {
        repos[pr.repository_name] = {
          organization: pr.organization,
          // prid -> PR, so each merge line can use its ref and be commented
          // with which module it brings in.
          prs: new Map(),
        };
      }
      repos[pr.repository_name].prs.set(pr.prid, pr);
    }
    // Non-OCA/odoo repos need an explicit entry even with nothing to merge
    // yet (missing) or already merged (present in this step's addons.yaml) -
    // doodba's base repos.yaml has no remote for them otherwise.
    const stageIfNonStandard = ({repository_name, organization}) => {
      if (this.#isStandardOrg(organization)) {
        return;
      }
      if (!repos[repository_name]) {
        repos[repository_name] = {organization, prs: new Map()};
      }
    };
    step.missing.forEach(stageIfNonStandard);
    step.merged.forEach(stageIfNonStandard);
    // js-yaml can't attach a comment to one array entry, so the merges block
    // is emitted by hand instead of via yaml.dump.
    const lines = [];
    for (const repo_name of Object.keys(repos).sort()) {
      const {organization, prs} = repos[repo_name];
      if (lines.length) {
        lines.push('');
      }
      lines.push(`${repo_name}:`);
      lines.push('  defaults:');
      lines.push('    depth: $DEPTH_MERGE');
      lines.push('  remotes:');
      lines.push(`    ${organization}: ${step.repo_urls[repo_name]}`);
      lines.push(`  target: ${organization} $ODOO_VERSION`);
      lines.push('  merges:');
      lines.push(`    - ${organization} $ODOO_VERSION`);
      for (const prid of Array.from(prs.keys()).sort((a, b) => a - b)) {
        lines.push(
          `    - ${organization} ${prs.get(prid).merge_ref}  # ${prs.get(prid).technical_name}`,
        );
      }
    }
    return `${lines.join('\n')}\n`;
  }

  #ciStatusMarker(ci_status) {
    if (ci_status === 'success') return '✅';
    if (ci_status === 'pending') return '⏳';
    if (ci_status === 'failure') return '❌';
    return '';
  }

  #buildStepCard(step) {
    const card = document.createElement('div');
    card.classList.add('migration-step');

    const title = document.createElement('h4');
    title.textContent = `Odoo ${step.version}`;
    card.appendChild(title);

    const columns = document.createElement('div');
    columns.classList.add('migration-step-columns');

    const addons_col = document.createElement('div');
    addons_col.classList.add('migration-step-col');
    const addons_label = document.createElement('label');
    addons_label.textContent = 'addons.yaml';
    const addons_textarea = document.createElement('textarea');
    addons_textarea.readOnly = true;
    addons_textarea.value = this.#makeAddonsYaml(step);
    addons_col.append(addons_label, addons_textarea);

    const repos_col = document.createElement('div');
    repos_col.classList.add('migration-step-col');
    const repos_label = document.createElement('label');
    repos_label.textContent = 'repos.yaml';
    const repos_textarea = document.createElement('textarea');
    repos_textarea.readOnly = true;
    repos_textarea.value = this.#hasReposYamlEntries(step)
      ? this.#makeReposYaml(step)
      : '# No pending migration PRs/MRs, and no other missing repos, for this version.\n';
    repos_col.append(repos_label, repos_textarea);

    columns.append(addons_col, repos_col);
    card.appendChild(columns);

    if (step.pending.length > 0) {
      const pending_info = document.createElement('div');
      pending_info.classList.add('migration-step-pending');
      pending_info.textContent = `⏳ Pending PR/MR: ${step.pending
        .map(
          p =>
            `${p.technical_name} (#${p.prid} ${this.#ciStatusMarker(p.ci_status)})`,
        )
        .join(', ')}`;
      card.appendChild(pending_info);
    }

    if (step.missing.length > 0) {
      const missing_info = document.createElement('div');
      missing_info.classList.add('migration-step-missing');
      missing_info.textContent = `❌ Missing (registered, no merge, no open PR): ${step.missing
        .map(m => m.technical_name)
        .join(', ')}`;
      card.appendChild(missing_info);
    }

    if (step.unknown.length > 0) {
      const unknown_info = document.createElement('div');
      unknown_info.classList.add('migration-step-unknown');
      unknown_info.textContent = t(
        '❓ Unknown to this system, not reported as missing: {0}',
        step.unknown.join(', '),
      );
      card.appendChild(unknown_info);
    }

    return card;
  }

  // Why a module got its size, or none.
  #effortReasons(effort) {
    const no_size = {
      no_older_version: t('no older version collected'),
      not_analyzed: t('its code is not analyzed'),
      nothing_measured: t('no fields, methods or views to measure'),
    }[effort.no_size];
    const reasons = no_size ? [no_size] : [];
    if (effort.elements) {
      reasons.push(t('fields, methods and views: {0}', effort.elements));
    }
    if (effort.api_changes) {
      reasons.push(t('breaking API changes: {0}', effort.api_changes));
    }
    if (effort.missing_models.length) {
      reasons.push(
        t('models gone from Odoo: {0}', effort.missing_models.join(', ')),
      );
    }
    if (effort.missing_methods) {
      reasons.push(
        t('redefined methods gone from Odoo: {0}', effort.missing_methods),
      );
    }
    if (effort.size && !effort.core_judged) {
      reasons.push(t('missing Odoo symbols not checked'));
    }
    if (effort.maybe_js) {
      reasons.push(t('may have JavaScript, not measured'));
    }
    return reasons.join(' · ');
  }

  // What to look at first in what runs today, whether it migrates or not.
  #buildReviewsCard(step) {
    const card = document.createElement('div');
    card.classList.add('migration-step');
    const title = document.createElement('h4');
    title.textContent = t(
      'Review first in {0}: {1} modules',
      step.version,
      step.reviews.length,
    );
    const list = document.createElement('ul');
    step.reviews.forEach(
      ({technical_name, organization, grave, advisories}) => {
        const item = document.createElement('li');
        const link = document.createElement('a');
        link.href = `/module/${encodeURIComponent(organization)}/${encodeURIComponent(technical_name)}`;
        link.textContent = technical_name;
        const reasons = [];
        if (advisories.length) {
          // "<package>: <advisory>", counted by package.
          const counts = new Map();
          advisories.forEach(advisory => {
            const name = advisory.slice(0, advisory.lastIndexOf(': '));
            counts.set(name, (counts.get(name) ?? 0) + 1);
          });
          const list_text = [...counts].map(([name, n]) => `${name} (${n})`);
          reasons.push(t('known vulnerabilities: {0}', list_text.join(', ')));
        }
        if (grave) reasons.push(t('grave security findings: {0}', grave));
        item.append(link, ` ${reasons.join(' · ')}`);
        list.appendChild(item);
      },
    );
    card.append(title, list);
    if (step.reviews.some(({grave}) => grave)) {
      const about = document.createElement('div');
      about.classList.add('migration-step-unknown');
      about.textContent = t(
        'Findings of a static analysis are for review, not confirmed vulnerabilities.',
      );
      card.appendChild(about);
    }
    return card;
  }

  // What reaching the last version takes: the modules left to port, sized.
  #buildEffortCard(step) {
    const card = document.createElement('div');
    card.classList.add('migration-step');
    const title = document.createElement('h4');
    title.textContent = t('Work left to reach {0}', step.version);
    card.appendChild(title);

    const sizes = ['S', 'M', 'L', null].map(
      size =>
        `${step.effort.filter(e => e.size === size).length} ${size ?? t('no estimate')}`,
    );
    const parts = [
      ['is-ready', t('ready, with dependencies'), step.merged.length],
      ['is-pr', t('in an open PR/MR'), step.pending.length],
      [
        'is-missing',
        step.missing.length
          ? t('to port ({0})', sizes.join(', '))
          : t('to port'),
        step.missing.length,
      ],
      ['is-unknown', t('unknown modules'), step.unknown.length],
    ];
    const total = parts.reduce((sum, [, , value]) => sum + value, 0);
    // The legend below says the same in text.
    const bar = document.createElement('div');
    bar.classList.add('migration-effort-bar');
    bar.setAttribute('aria-hidden', 'true');
    const tally = document.createElement('div');
    tally.classList.add('migration-effort-tally');
    parts.forEach(([class_name, label, value]) => {
      const segment = document.createElement('span');
      segment.classList.add(class_name);
      segment.style.flexGrow = value;
      if (value) bar.appendChild(segment);
      const item = document.createElement('span');
      const dot = document.createElement('i');
      dot.classList.add(class_name);
      dot.setAttribute('aria-hidden', 'true');
      const number = document.createElement('strong');
      number.textContent = value;
      const percent = total ? Math.round((value * 100) / total) : 0;
      item.append(dot, number, ` ${label} · ${percent} %`);
      tally.appendChild(item);
    });
    card.append(bar, tally);

    const note = (class_name, text) => {
      const elem = document.createElement('div');
      elem.classList.add(class_name);
      elem.textContent = text;
      card.appendChild(elem);
    };
    if (step.unknown.length) {
      note(
        'migration-step-pending',
        t(
          'Unknown modules are not in this estimate: private or uncollected addons can be most of the work.',
        ),
      );
    }
    if (this.#whole_repos.length) {
      note(
        'migration-step-pending',
        t(
          'Not covered, taken whole with "*": {0}',
          this.#whole_repos.join(', '),
        ),
      );
    }
    if (step.core_removed.length) {
      note(
        'migration-step-unknown',
        t('Gone from Odoo itself: {0}', step.core_removed.join(', ')),
      );
    }

    if (step.effort.length) {
      const order = ['L', 'M', 'S', null];
      const table = document.createElement('table');
      table.classList.add('migration-effort');
      const head = table.createTHead().insertRow();
      [t('Size'), t('Module'), t('Judged by'), t('Why')].forEach(text => {
        const th = document.createElement('th');
        th.scope = 'col';
        th.textContent = text;
        head.appendChild(th);
      });
      const body = table.createTBody();
      [...step.effort]
        .sort(
          (a, b) =>
            order.indexOf(a.size) - order.indexOf(b.size) ||
            b.elements - a.elements,
        )
        .forEach(effort => {
          const row = body.insertRow();
          row.insertCell().textContent = effort.size ?? '?';
          const name = row.insertCell();
          if (effort.base) {
            const [org, base_name, version] = effort.base;
            const link = document.createElement('a');
            link.href = `/module/${encodeURIComponent(org)}/${encodeURIComponent(base_name)}`;
            link.textContent = effort.technical_name;
            name.appendChild(link);
            row.insertCell().textContent = `${org} ${version}`;
          } else {
            name.textContent = effort.technical_name;
            row.insertCell();
          }
          row.insertCell().textContent = this.#effortReasons(effort);
        });
      card.appendChild(table);
      note(
        'migration-step-unknown',
        t(
          'A rough size to sort the work, not hours. Porting only: data migration and testing are not included.',
        ),
      );
    }
    return card;
  }

  #showResults(steps) {
    this.#steps = steps;
    this.#el_result.replaceChildren();
    if (steps.length === 0) {
      const empty = document.createElement('div');
      empty.textContent =
        'No Odoo versions found in this range. Check the selected "From"/"To" versions.';
      this.#el_result.appendChild(empty);
    } else {
      const target = steps.at(-1);
      if (target.effort) {
        this.#el_result.appendChild(this.#buildEffortCard(target));
      }
      if (steps[0].reviews?.length) {
        this.#el_result.appendChild(this.#buildReviewsCard(steps[0]));
      }
      steps.forEach(step =>
        this.#el_result.appendChild(this.#buildStepCard(step)),
      );
    }
    this.#el_drag_panel.style.display = 'none';
    this.#el_packs.style.display = 'none';
    this.#el_result.style.display = '';
    this.#el_save.style.display = '';
  }

  #fillOdooVersionsSearchOptions() {
    this.#el_search_select_from.replaceChildren();
    this.#el_search_select_to.replaceChildren();
    this.getFetchData('odoo_versions').forEach(({value}) => {
      this.#el_search_select_from.add(new Option(value));
      this.#el_search_select_to.add(new Option(value));
    });
    // odoo_versions is newest-first; default "From" to the oldest version,
    // since planning a jump from the newest version to itself is a no-op,
    // and "To" to the newest version.
    this.#el_search_select_from.selectedIndex =
      this.#el_search_select_from.options.length - 1;
    this.#el_search_select_to.selectedIndex = 0;
  }

  #readFileAsText(file) {
    return new Promise((resolve, reject) => {
      const reader = new FileReader();
      reader.onload = () => {
        resolve(reader.result);
      };
      reader.onerror = err => {
        reject(err);
      };
      reader.readAsText(file);
    });
  }

  async #plan(modules) {
    if (modules.length === 0) {
      throw new Error(t('No modules found in the file.'));
    }
    const from_ver =
      this.#el_search_select_from.value ||
      this.getFetchData('odoo_versions')[0].value;
    const formData = new FormData();
    formData.append('from_version', from_ver);
    formData.append('to_version', this.#el_search_select_to.value);
    modules.forEach(mod_name => formData.append('modules', mod_name));
    const data = await getService('requests').post('/doodba/migration/plan', {
      body: formData,
    });
    if (!data.ok) {
      throw new Error(t('Server responded with {0}', data.status));
    }
    this.#showResults(await data.json());
    this.#el_search_select_from.disabled = true;
    this.#el_search_select_to.disabled = !this.#replans;
    setDragPanelProcessing(this.#el_drag_panel, false);
  }

  // Reads, parses and posts `file` in one guarded path so a malformed
  // addons.yaml or a request failure both surface the same way instead of
  // one of them silently doing nothing.
  async #processFile(file) {
    setDragPanelProcessing(this.#el_drag_panel, true);
    try {
      const file_text = await this.#readFileAsText(file);
      const entries = Object.entries(yaml.load(file_text));
      this.#whole_repos = entries
        .filter(([, modules]) => [modules].flat().includes('*'))
        .map(([repo]) => repo);
      await this.#plan(
        entries.flatMap(([, modules]) => modules).filter(name => name !== '*'),
      );
    } catch (_err) {
      showDragPanelError(
        this.#el_drag_panel,
        'Could not process the file. Check its content and try again.',
      );
    }
  }

  async onDrop(ev) {
    ev.preventDefault();
    const file = ev.dataTransfer.items[0]?.getAsFile();
    if (isYamlFile(file)) {
      this.#processFile(file);
    } else {
      showDragPanelError(this.#el_drag_panel, 'Please drop a .yaml/.yml file.');
    }
  }

  async onClick(ev) {
    ev.preventDefault();
    const elem = window.document.createElement('input');
    elem.type = 'file';
    elem.hidden = true;
    elem.setAttribute('accept', '.yaml,.yml');
    elem.addEventListener('change', ev_chg => {
      const file = ev_chg.target.files[0];
      if (isYamlFile(file)) {
        this.#processFile(file);
      }
    });
    document.body?.appendChild(elem);
    elem.click();
    document.body?.removeChild(elem);
  }
}

registerComponent('doodba-migration-plan', DoodbaMigrationPlan);
