import { defineConfig, globalIgnores } from "eslint/config";
import nextVitals from "eslint-config-next/core-web-vitals";
import nextTs from "eslint-config-next/typescript";

const eslintConfig = defineConfig([
  ...nextVitals,
  ...nextTs,
  // Override default ignores of eslint-config-next.
  globalIgnores([
    // Default ignores of eslint-config-next:
    ".next/**",
    "out/**",
    "build/**",
    "next-env.d.ts",
    // Vendored third-party code (KasmVNC noVNC fork) — not ours to lint.
    "src/vendor/**",
    // Vendored, minified third-party bundle (RustDesk web core) — same.
    "public/vendor/**",
  ]),
  // Plain Node scripts run with `node scripts/…` (CommonJS on purpose: no build step, no "type": "module").
  {
    files: ["scripts/**/*.js"],
    rules: { "@typescript-eslint/no-require-imports": "off" },
  },
]);

export default eslintConfig;
