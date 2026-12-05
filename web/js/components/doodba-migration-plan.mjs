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
import {t} from '@app/utils/i18n';

class DoodbaMigrationPlan extends Component {
  #el_search_select_from = null;
  #el_search_select_to = null;
  #el_drag_panel = null;
  #el_result = null;
  #el_save = null;
  #steps = [];
  #project = null;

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
  }

  async onStart() {
    super.onStart();
    this.#fillOdooVersionsSearchOptions();
    // Arriving from a Doodba project page: plan with that project's addons.
    const params = new URLSearchParams(window.location.search);
    const project = params.get('project');
    if (project) {
      const [, , from_ver] = project.split('/');
      const to_ver = params.get('to');
      // "org/repo 11.0": the project is the source, not just a version.
      const [org, repo] = project.split('/');
      this.#el_search_select_from.replaceChildren(
        new Option(`${org}/${repo} ${from_ver}`, from_ver),
      );
      if (to_ver) this.#el_search_select_to.value = to_ver;
      this.#project = project;
      await this.#planProject(project);
      // Plans come from the project, not a dropped file: changing a version re-plans.
      this.#el_search_select_to.addEventListener('change', () =>
        this.#planProject(project),
      );
    }
  }

  async #planProject(project) {
    // Back to the loading panel while (re)planning.
    this.#el_result.style.display = 'none';
    this.#el_save.style.display = 'none';
    this.#el_drag_panel.style.display = '';
    this.#el_search_select_to.disabled = true;
    setDragPanelProcessing(this.#el_drag_panel, true);
    try {
      await this.#plan(
        await getService('requests').getJSON(
          `/project/${project.split('/').map(encodeURIComponent).join('/')}/addons`,
        ),
      );
    } catch (_err) {
      showDragPanelError(
        this.#el_drag_panel,
        'Could not load the project addons.',
      );
      this.#el_search_select_to.disabled = false;
    }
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

  #showResults(steps) {
    this.#steps = steps;
    this.#el_result.replaceChildren();
    if (steps.length === 0) {
      const empty = document.createElement('div');
      empty.textContent =
        'No Odoo versions found in this range. Check the selected "From"/"To" versions.';
      this.#el_result.appendChild(empty);
    } else {
      steps.forEach(step =>
        this.#el_result.appendChild(this.#buildStepCard(step)),
      );
    }
    this.#el_drag_panel.style.display = 'none';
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
    this.#el_search_select_to.disabled = !this.#project;
    setDragPanelProcessing(this.#el_drag_panel, false);
  }

  // Reads, parses and posts `file` in one guarded path so a malformed
  // addons.yaml or a request failure both surface the same way instead of
  // one of them silently doing nothing.
  async #processFile(file) {
    setDragPanelProcessing(this.#el_drag_panel, true);
    try {
      const file_text = await this.#readFileAsText(file);
      const yaml_data = yaml.load(file_text);
      await this.#plan(Object.values(yaml_data).flat());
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
