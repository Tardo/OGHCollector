// Copyright 2026 Alexandre D. Díaz
import * as yaml from 'js-yaml';

const isWildcard = name => /[*?[]/.test(name);

// What someone writes or loads to describe an Odoo: plain technical names, or a
// doodba addons.yaml (a name never has a ":"), several documents included. Its
// wildcards name no module, so they're kept apart: {repository: ["*", ...]}.
// ENV/ONLY maps are skipped. Throws on malformed YAML.
export function parseModuleList(text) {
  if (!text.includes(':')) {
    return {names: [...new Set(text.match(/\w[\w-]*/g) ?? [])], wildcards: {}};
  }
  const names = new Set();
  const wildcards = {};
  for (const doc of yaml.loadAll(text)) {
    for (const [repo, modules] of Object.entries(doc ?? {})) {
      if (!Array.isArray(modules)) continue;
      for (const name of modules.filter(m => typeof m === 'string')) {
        if (!isWildcard(name)) {
          names.add(name);
        } else if (!wildcards[repo]?.includes(name)) {
          (wildcards[repo] ??= []).push(name);
        }
      }
    }
  }
  return {names: [...names], wildcards};
}

// `wildcards` as text: "repo" when taken whole, else "repo (web_*)".
export function wildcardNames(wildcards = {}) {
  return Object.entries(wildcards).map(([repo, globs]) =>
    globs.includes('*') ? repo : `${repo} (${globs.join(', ')})`,
  );
}
