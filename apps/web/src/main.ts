import { createApp } from 'vue';
import { createPinia } from 'pinia';
import router from './router';
import App from './App.vue';
import 'uno.css';
import './styles/main.css';

const app = createApp(App);
app.use(createPinia());
app.use(router);

app.mount('#app');

if (import.meta.env.DEV) {
  console.log('🚀 班级门户开发模式启动');
  console.log('📦 Vue 3 + TypeScript + UnoCSS + Pinia + Vue Router');
}
