import {defineConfig} from 'vitest/config';
export default defineConfig({test:{include:['src/**/*.test.ts','scripts/tests/client-certificates.test.ts'],exclude:['node_modules/**','.runtime-build/**','src-tauri/target/**','dist/**'],environment:'node'}});
