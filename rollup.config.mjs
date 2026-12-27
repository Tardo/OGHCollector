/* eslint-disable */
import alias from '@rollup/plugin-alias';
import {nodeResolve} from '@rollup/plugin-node-resolve';
import commonjs from "@rollup/plugin-commonjs";
import json from '@rollup/plugin-json';
import terser from '@rollup/plugin-terser';
import autoprefixer from 'autoprefixer';
import cssnano from 'cssnano';
import path from 'path';
import analyze from 'rollup-plugin-analyzer';
import {libStylePlugin} from 'rollup-plugin-lib-style';

const is_production = process.env.NODE_ENV === 'production';

// Identifies this build: the bundle carries it (`virtual:build-id`) and the
// server puts the one in static/auto/build-id.txt in every page, so main.mjs
// can tell a page cached from before a deploy (see web/js/utils/build-id.mjs).
const build_id = Date.now().toString(36);
const build_id_plugin = {
  name: 'build-id',
  resolveId: id => (id === 'virtual:build-id' ? '\0build-id' : null),
  load: id => (id === '\0build-id' ? `export default '${build_id}';` : null),
  generateBundle() {
    this.emitFile({type: 'asset', fileName: 'build-id.txt', source: build_id});
  },
};

export default [
  {
    input: [
      'web/js/main.mjs',
      'web/js/pages/dashboard.mjs',
      'web/js/pages/landing.mjs',
      'web/js/pages/localization.mjs',
      'web/js/pages/osv.mjs',
      'web/js/pages/migration.mjs',
      'web/js/pages/projects.mjs',
      'web/js/pages/doodba_tools/converter.mjs',
      'web/js/pages/doodba_tools/dependency-resolver.mjs',
      'web/js/pages/doodba_tools/migration-plan.mjs',
      'web/js/pages/api-doc.mjs',
      'web/js/pages/mcp-info.mjs',
      'web/js/pages/atlas.mjs',
      'web/js/pages/logs.mjs',
      'web/js/pages/module.mjs',
      'web/js/pages/modules.mjs',
      'web/js/pages/favorites.mjs',
      'web/js/pages/pack.mjs',
      'web/js/pages/committer.mjs',
      'web/js/pages/committers.mjs',
      'web/js/pages/scan.mjs',
      'web/js/pages/workflows.mjs',
    ],
    output: {
      sourcemap: (!is_production && 'inline') || false,
      format: 'esm',
      dir: 'static/auto/',
      entryFileNames: '[name].mjs',
      // Stable (unhashed) name for the chunk minimal_layout.html
      // modulepreloads, so the browser can fetch it in parallel with the
      // entry script instead of discovering it only after it's parsed.
      // module-search is listed too for whenever Rollup's automatic
      // chunking happens to split it out on its own (it currently doesn't -
      // both module.mjs and modules.mjs pull it in via modules.mjs, since
      // that entry alone already needs all of it).
      chunkFileNames: chunk =>
        ['mirlo', 'module-search'].includes(chunk.name)
          ? '[name].mjs'
          // content-hashed chunks live under chunks/ so the server can cache
          // that folder forever without risking stale unhashed files (see
          // crates/server/src/main.rs)
          : 'chunks/[name]-[hash].mjs',
    },
    plugins: [
      alias({
        entries: [
          {
            find: '@app',
            replacement: path.resolve('web/js'),
          },
          {
            find: '@scss',
            replacement: path.resolve('web/scss'),
          },
        ],
      }),
      nodeResolve({
        preferBuiltins: false,
        browser: true,
      }),
      commonjs({
        include: /node_modules/,
      }),
      json(),
      build_id_plugin,

      libStylePlugin({
        importCSS: false,
        scopedName: '[local]',
        customPath: './web',
        sassOptions: {
          // quietDeps: bootstrap's own scss is riddled with @import/color-
          // function deprecations we can't fix upstream. silenceDeprecations
          // ['import']: our partials use @import too - a real @use/@forward
          // migration is a much bigger, riskier change than "fix the build
          // warnings" calls for.
          quietDeps: true,
          silenceDeprecations: ['import'],
        },
        postCssPlugins: is_production && [autoprefixer(), cssnano()] || [autoprefixer()],
      }),

      is_production && terser(),
      is_production && analyze(),
    ],
    onwarn(warning, warn) {
      // mcp-info.mjs is scss-only (no interactive JS for that page) - an
      // empty JS chunk there is expected, not a build problem.
      if (warning.code === 'EMPTY_BUNDLE') {
        return;
      }
      warn(warning);
    },
    watch: {
      clearScreen: false,
      include: [
        'web/js/**',
        'web/scss/**',
      ],
    },
  },
];
