// Lets Node run the UI's TypeScript modules as they are, for tests: imports written without an
// extension ("./score") are tried again as ".ts". Node strips the types itself.
//
//   node --import ./tools/ci/ts-resolve.mjs --test tools/ci/*.test.mjs
import { registerHooks } from "node:module";

registerHooks({
  resolve(specifier, context, next) {
    try {
      return next(specifier, context);
    } catch (e) {
      if (e?.code !== "ERR_MODULE_NOT_FOUND" || !/^\.\.?\//.test(specifier) || /\.\w+$/.test(specifier)) throw e;
      return next(`${specifier}.ts`, context);
    }
  },
});
