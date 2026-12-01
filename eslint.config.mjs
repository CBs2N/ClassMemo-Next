const { default: vueTypescript } = await import('@vue/eslint-config-typescript')
const { default: vuePrettier } = await import('@vue/eslint-config-prettier')
const { default: unocssConfig } = await import('@unocss/eslint-config/flat')

export default [
  { ignores: ['**/dist/**', '**/node_modules/**', '**/*.d.ts', '**/*.config.*', '**/coverage/**'] },
  ...vueTypescript(),
  vuePrettier,
  unocssConfig,
  {
    rules: {
      'vue/multi-word-component-names': 'off',
      '@typescript-eslint/no-unused-vars': ['warn', { argsIgnorePattern: '^_' }],
      'prefer-const': 'error',
      'no-console': ['warn', { allow: ['warn', 'error'] }]
    }
  }
]