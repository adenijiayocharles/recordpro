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
    languageOptions: { globals: globals.browser },
    plugins: { "react-hooks": reactHooks },
    rules: {
      ...reactHooks.configs.recommended.rules,
      // Screens load their data in effects and show a "loading" flag while they do. That is how
      // every view here works, and moving all of it to a data library is a separate decision.
      "react-hooks/set-state-in-effect": "off",
      // TanStack Table returns functions the compiler rule cannot track; the grid is not compiled.
      "react-hooks/incompatible-library": "off",
      // TypeScript already reports unused names (noUnusedLocals); `_name` marks one on purpose.
      "@typescript-eslint/no-unused-vars": ["error", { argsIgnorePattern: "^_", varsIgnorePattern: "^_", ignoreRestSiblings: true }],
    },
  },
);
