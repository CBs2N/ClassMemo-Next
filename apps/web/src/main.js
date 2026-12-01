import { createApp } from 'vue'
import { createPinia } from 'pinia'
import App from './App.vue'
import router from './router'

import './styles/production.css'
import './legacy/styles.js'
import './styles/avatar.css'
import './styles/perf.css'

createApp(App).use(createPinia()).use(router).mount('#app')
