<script setup lang="ts">
  import { ref, reactive, onMounted } from 'vue';
  import { useRouter, useRoute } from 'vue-router';
  import AuthLayout from '@layouts/AuthLayout.vue';
  import { useAuthStore } from '@stores/auth';
  import { useTheme } from '@composables/useTheme';
  import { getServerUrl, setServerUrl } from '@api/client';

  const router = useRouter();
  const route = useRoute();
  const authStore = useAuthStore();
  const { init } = useTheme();

  const loading = ref(false);
  const error = ref('');
  const serverUrl = ref(getServerUrl());
  const serverMessage = ref('');
  const form = reactive({
    username: '',
    password: '',
    remember: false,
  });

  const redirect = (route.query.redirect as string) || '/';

  onMounted(() => {
    init();
    if (authStore.isLoggedIn) router.replace(redirect);
  });

  function saveServerUrl() {
    try {
      setServerUrl(serverUrl.value);
      serverMessage.value = serverUrl.value.trim() ? '服务器地址已保存' : '已恢复默认服务器地址';
      error.value = '';
    } catch (e: any) {
      serverMessage.value = '';
      error.value = e.message || '服务器地址无效';
    }
  }

  async function handleLogin() {
    error.value = '';
    loading.value = true;
    try {
      setServerUrl(serverUrl.value);
      await authStore.login(form.username, form.password, form.remember);
      router.replace(redirect);
    } catch (e: any) {
      error.value = e.message || '登录失败，请重试';
    } finally {
      loading.value = false;
    }
  }
</script>

<template>
  <AuthLayout>
    <template #title>登录</template>

    <div class="center-wrap">
      <div class="animate-pop-in panel max-w-md w-full">
        <h1
          class="mb-2 from-primary-500 to-purple-500 bg-gradient-to-r bg-clip-text text-center text-3xl text-transparent font-extrabold tracking-wider"
        >
          班级门户
        </h1>
        <p class="sub mb-8 text-center">请登录以继续</p>

        <div v-if="error" class="alert mb-6" role="alert">{{ error }}</div>

        <form @submit.prevent="handleLogin" class="space-y-4">
          <div class="field">
            <label for="username" class="text-muted mb-1.5 block text-sm font-medium">用户名 / 学号</label>
            <input id="username" v-model="form.username" type="text" autocomplete="username" class="input" placeholder="输入用户名或学号" required />
          </div>

          <div class="field">
            <label for="password" class="text-muted mb-1.5 block text-sm font-medium">密码</label>
            <input id="password" v-model="form.password" type="password" autocomplete="current-password" class="input" placeholder="输入密码" required />
          </div>

          <div class="field flex items-center gap-2">
            <input id="remember" v-model="form.remember" type="checkbox" class="h-4 w-4 border-border-light rounded text-primary-500 dark:border-border-dark focus:ring-primary-500" />
            <label for="remember" class="text-muted cursor-pointer text-sm">记住我 (7天免登录)</label>
          </div>

          <button type="submit" class="w-full py-3 text-lg btn-primary" :disabled="loading">
            <span v-if="loading">登录中...</span>
            <span v-else>登录</span>
          </button>
        </form>

        <details class="mt-5 rounded-lg border border-border-light p-3 dark:border-border-dark">
          <summary class="text-muted cursor-pointer text-sm font-medium">服务器设置（桌面端/远程服务）</summary>
          <div class="mt-3 space-y-2">
            <input v-model="serverUrl" type="text" class="input w-full" placeholder="留空使用当前站点；桌面端默认 http://localhost:3000" />
            <div class="flex items-center justify-between gap-2">
              <button type="button" class="btn btn-ghost text-sm" @click="saveServerUrl">保存地址</button>
              <span class="text-muted text-xs">例如 http://192.168.1.10:3000</span>
            </div>
            <p v-if="serverMessage" class="text-xs text-green-600 dark:text-green-400">{{ serverMessage }}</p>
          </div>
        </details>

        <p v-if="false" class="text-muted mt-6 text-center text-sm">本地演示账号：admin / ChangeMe123!</p>
        <p class="text-muted mt-6 text-center text-sm">没有账号？联系管理员开通</p>
      </div>
    </div>
  </AuthLayout>
</template>

<style scoped>
  .center-wrap {
    display: flex;
    justify-content: center;
    align-items: center;
    min-height: 60vh;
  }
</style>
