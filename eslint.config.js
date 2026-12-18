import js from "@eslint/js";
import globals from "globals";
import reactHooks from "eslint-plugin-react-hooks";
import tseslint from "typescript-eslint";

export default tseslint.config(
  { ignores: ["dist", "src-tauri", "node_modules"] },
  js.configs.recommended,
  ...tseslint.configs.recommended,
  {
    files: ["src/**/*.{ts,tsx}"],
    // Type information lets the rules below see which values are promises.
    languageOptions: { globals: globals.browser, parserOptions: { projectService: true, tsconfigRootDir: import.meta.dirname } },
    plugins: { "react-hooks": reactHooks },
    rules: {
      ...reactHooks.configs.recommended.rules,
      // Screens load their data in effects and show a "loading" flag while they do. That is how
      // every view here works, and moving all of it to a data library is a separate decision.
      "react-hooks/set-state-in-effect": "off",
      // TanStack Table returns functions the compiler rule cannot track; the grid is not compiled.
      "react-hooks/incompatible-library": "off",
      // A promise nobody awaits or catches turns a failure into silence. `void` marks one left on purpose.
      "@typescript-eslint/no-floating-promises": "error",
      // An async function passed where a plain callback is expected hides its rejection.
      "@typescript-eslint/no-misused-promises": ["error", { checksVoidReturn: { attributes: false } }],
      // TypeScript already reports unused names (noUnusedLocals); `_name` marks one on purpose.
      "@typescript-eslint/no-unused-vars": ["error", { argsIgnorePattern: "^_", varsIgnorePattern: "^_", ignoreRestSiblings: true }],
    },
  },
);
