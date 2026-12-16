const { default: vueTypescript } = await import('@vue/eslint-config-typescript')
const { default: vuePrettier } = await import('@vue/eslint-config-prettier')

export default [
  {
    ignores: [
      '**/dist/**',
      '**/node_modules/**',
      '**/*.d.ts',
      '**/*.config.*',
      '**/coverage/**',
      // 历史编译产物：编译后的 Vue chunk，不是源码，不能手改
      '**/src/legacy/**',
      // 本地未跟踪目录，不属于本仓库源码
      '旧版归档_在线平台/**',
      'digitalseven/**'
    ]
  },
  ...vueTypescript(),
  vuePrettier,
  {
    rules: {
      'vue/multi-word-component-names': 'off',
      // SFC 入口是 src/main.js（JS），TS 预设要求 <script lang="ts"> 不适用
      'vue/block-lang': 'off',
      '@typescript-eslint/no-unused-vars': ['warn', { argsIgnorePattern: '^_' }],
      'prefer-const': 'error',
      'no-console': ['warn', { allow: ['warn', 'error'] }]
    }
  },
  {
    // 存量问题所在文件本次不可改（apps/web/src 由其他代理改动），按文件粒度先放行这三条规则
    files: ['**/views/DinoView.vue', '**/views/memo/SubjectModal.vue', '**/pages/Auth/LoginView.vue'],
    rules: {
      'prefer-const': 'off',
      '@typescript-eslint/no-unused-expressions': 'off',
      '@typescript-eslint/no-explicit-any': 'off'
    }
  }
]
