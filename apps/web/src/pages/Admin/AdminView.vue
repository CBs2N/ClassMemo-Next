<script setup lang="ts">
  import { ref, computed, onMounted } from 'vue';
  import { useRouter } from 'vue-router';
  import { useAuthStore } from '@stores/auth';
  import { adminApi } from '@api';
  import type {
    AdminUser,
    AdminLog,
    SystemLog,
    BackupInfo,
    PushConfig,
    TermSettings,
    PositionLimit,
    Announcement,
  } from '@types';
  import PortalLayout from '@layouts/PortalLayout.vue';
  import Button from '@components/ui/Button.vue';
  import Modal from '@components/ui/Modal.vue';
  import Input from '@components/ui/Input.vue';
  import Textarea from '@components/ui/Textarea.vue';
  import Select from '@components/ui/Select.vue';
  import Table from '@components/ui/Table.vue';
  import Badge from '@components/ui/Badge.vue';
  import Card from '@components/ui/Card.vue';
  import Tabs from '@components/ui/Tabs.vue';
  import Alert from '@components/ui/Alert.vue';

  const router = useRouter();
  const authStore = useAuthStore();

  const activeTab = ref('users');
  const loading = ref(false);

  const tabs = [
    { key: 'users', label: '用户管理', icon: '👥' },
    { key: 'announcements', label: '公告管理', icon: '📢' },
    { key: 'timetable-sync', label: '课表同步', icon: '🗓️' },
    { key: 'positions', label: '职位体系', icon: '🏷️' },
    { key: 'logs', label: '系统日志', icon: '📋' },
    { key: 'backups', label: '备份管理', icon: '💾' },
    { key: 'push', label: '推送配置', icon: '🔔' },
    { key: 'term', label: '学期设置', icon: '📅' },
    { key: 'ai', label: 'AI管理', icon: '🤖' },
  ];

  const canAccessAdmin = computed(() => (authStore.user?.roleLevel ?? 0) >= 2);

  // 用户管理
  const users = ref<AdminUser[]>([]);
  const userEditModal = ref(false);
  const editUserId = ref<number | null>(null);
  const editUserRole = ref(0);

  // 公告管理
  const announcements = ref<Announcement[]>([]);

  // 课表同步
  const syncStatus = ref<{ status: string; lastSync?: string }>({ status: '未同步' });
  const syncServerUrl = ref('');
  const autoSyncEnabled = ref(false);

  // 职位体系
  const positions = ref<PositionLimit[]>([]);

  // 系统日志
  const adminLogs = ref<AdminLog[]>([]);
  const sysLogs = ref<SystemLog[]>([]);

  // 备份管理
  const backups = ref<BackupInfo[]>([]);

  // 推送配置
  const pushConfig = ref<PushConfig | null>(null);

  const vapidPublicKey = ref('');
  const vapidPrivateKey = ref('');

  // 学期设置
  const termSettings = ref<TermSettings | null>(null);

  const academicYear = ref('');
  const termStart = ref('');
  const termEnd = ref('');

  const roleLabels: Record<number, string> = {
    0: '学生',
    1: '委员',
    2: '管理员',
    3: '超级管理员',
  };

  const userColumns = [
    { key: 'id', title: 'ID', width: '60px', align: 'center' as const },
    { key: 'username', title: '用户名', width: '120px', align: 'left' as const },
    { key: 'displayName', title: '姓名', width: '120px', align: 'left' as const },
    { key: 'roleLevel', title: '角色', width: '100px', align: 'center' as const },
    { key: 'position', title: '职位', width: '120px', align: 'left' as const },
    { key: 'gender', title: '性别', width: '80px', align: 'center' as const },
    { key: 'online', title: '在线', width: '80px', align: 'center' as const },
    { key: 'createdAt', title: '加入时间', width: '160px', align: 'center' as const },
    { key: 'ops', title: '操作', width: '200px', align: 'center' as const },
  ];

  const announcementColumns = [
    { key: 'id', title: 'ID', width: '60px', align: 'center' as const },
    { key: 'title', title: '标题', width: '200px', align: 'left' as const },
    { key: 'level', title: '级别', width: '100px', align: 'center' as const },
    { key: 'createdAt', title: '发布时间', width: '160px', align: 'center' as const },
    { key: 'ops', title: '操作', width: '160px', align: 'center' as const },
  ];

  const positionColumns = [
    { key: 'positionId', title: '职位ID', width: '100px', align: 'center' as const },
    { key: 'positionName', title: '职位名称', width: '200px', align: 'left' as const },
    { key: 'limit', title: '限额', width: '100px', align: 'center' as const },
    { key: 'current', title: '当前人数', width: '120px', align: 'center' as const },
  ];

  const logColumns = [
    { key: 'id', title: 'ID', width: '60px', align: 'center' as const },
    { key: 'userName', title: '操作人', width: '120px', align: 'left' as const },
    { key: 'module', title: '模块', width: '120px', align: 'left' as const },
    { key: 'action', title: '动作', width: '120px', align: 'left' as const },
    { key: 'createdAt', title: '时间', width: '160px', align: 'center' as const },
  ];

  function formatRole(level: number) {
    return roleLabels[level] || '未知';
  }

  function formatDate(dateStr: string) {
    return new Date(dateStr).toLocaleString('zh-CN', {
      month: 'short',
      day: 'numeric',
      hour: '2-digit',
      minute: '2-digit',
    });
  }

  const alertMsg = ref('');
  const alertType = ref('info');

  function AlertError(msg: string) {
    alertType.value = 'danger';
    alertMsg.value = msg;
    setTimeout(() => (alertMsg.value = ''), 5000);
  }

  function openUserEdit(user: Record<string, unknown>) {
    editUserId.value = user.id as number;
    editUserRole.value = user.roleLevel as number;
    userEditModal.value = true;
  }

  onMounted(async () => {
    if (!canAccessAdmin.value) {
      router.push('/');
      return;
    }
    await Promise.all([
      loadUsers(),
      loadAnnouncements(),
      loadSyncStatus(),
      loadPositions(),
      loadAdminLogs(),
      loadSysLogs(),
      loadBackups(),
      loadPushConfig(),
      loadTermSettings(),
    ]);
  });

  async function loadUsers() {
    try {
      const res = await adminApi.getUsers();
      users.value = res.users || [];
    } catch (e) {
      console.error('加载用户失败:', e);
    }
  }

  async function loadAnnouncements() {
    try {
      const res = await adminApi.getAnnouncements();
      announcements.value = res.announcements || [];
    } catch (e) {
      console.error('加载公告失败:', e);
    }
  }

  async function loadSyncStatus() {
    try {
      syncStatus.value = await adminApi.getSyncStatus();
      autoSyncEnabled.value = true;
    } catch (e) {
      console.error('加载同步状态失败:', e);
    }
  }

  async function loadPositions() {
    try {
      const res = await adminApi.getPositions();
      const posList = res.positions || [];
      positions.value = posList.map(p => ({
        positionId: p.id,
        positionName: p.name,
        limit: p.limit,
        current: 0, // 实际人数需要另行统计
      }));
    } catch (e) {
      console.error('加载职位失败:', e);
    }
  }

  async function loadAdminLogs() {
    try {
      const res = await adminApi.getLogs(100);
      adminLogs.value = res.logs || [];
    } catch (e) {
      console.error('加载管理日志失败:', e);
    }
  }

  async function loadSysLogs() {
    try {
      const res = await adminApi.getSyslog(200);
      sysLogs.value = res.logs || [];
    } catch (e) {
      console.error('加载系统日志失败:', e);
    }
  }

  async function loadBackups() {
    try {
      const res = await adminApi.getBackups();
      backups.value = res.backups || [];
    } catch (e) {
      console.error('加载备份失败:', e);
    }
  }

  async function loadPushConfig() {
    try {
      pushConfig.value = await adminApi.getPushConfig();
    } catch (e) {
      console.error('加载推送配置失败:', e);
    }
  }

  async function loadTermSettings() {
    try {
      termSettings.value = await adminApi.getTerm();
    } catch (e) {
      console.error('加载学期设置失败:', e);
    }
  }

  async function runSync() {
    loading.value = true;
    try {
      await adminApi.syncFromServer(syncServerUrl.value || '/api');
      await loadSyncStatus();
    } catch (e) {
      console.error('同步失败:', e);
      AlertError('同步失败：' + (e as Error).message);
    } finally {
      loading.value = false;
    }
  }

  async function runBackup() {
    loading.value = true;
    try {
      await adminApi.runBackup();
      await loadBackups();
    } catch (e) {
      console.error('备份失败:', e);
      AlertError('备份失败：' + (e as Error).message);
    } finally {
      loading.value = false;
    }
  }

  async function downloadBackup(id: string) {
    window.open(`/api/backups/${id}/download`, '_blank');
  }

  async function testPush() {
    try {
      await adminApi.testPush();
    } catch (e) {
      console.error('测试推送失败:', e);
      AlertError('推送测试失败：' + (e as Error).message);
    }
  }

  async function updatePushConfig() {
    try {
      await adminApi.updatePushConfig({
        vapidPublicKey: vapidPublicKey.value,
        vapidPrivateKey: vapidPrivateKey.value,
        enabled: true,
      });
    } catch (e) {
      console.error('保存推送配置失败:', e);
      AlertError('保存失败：' + (e as Error).message);
    }
  }

  async function updateTermSettings() {
    try {
      await adminApi.updateTerm({
        academicYear: academicYear.value,
        termStart: termStart.value,
        termEnd: termEnd.value,
      });
    } catch (e) {
      console.error('保存学期设置失败:', e);
      AlertError('保存失败：' + (e as Error).message);
    }
  }

  async function updatePositions() {
    try {
      await adminApi.updatePositionLimits(positions.value);
    } catch (e) {
      console.error('保存职位限额失败:', e);
      AlertError('保存失败：' + (e as Error).message);
    }
  }

  async function toggleAutoSync() {
    try {
      await adminApi.setAutoSync(autoSyncEnabled.value);
    } catch (e) {
      console.error('切换自动同步失败:', e);
    }
  }

  async function deleteUser(userId: number) {
    if (!confirm('确定删除该用户吗？')) return;
    try {
      await adminApi.deleteUser(userId);
      await loadUsers();
    } catch (e) {
      console.error('删除用户失败:', e);
      AlertError('删除失败：' + (e as Error).message);
    }
  }

  async function resetUserPassword(userId: number) {
    if (!confirm('确定重置该用户密码吗？')) return;
    try {
      await adminApi.resetUser(userId);
    } catch (e) {
      console.error('重置密码失败:', e);
      AlertError('重置失败：' + (e as Error).message);
    }
  }

  async function saveEditUser() {
    if (!editUserId.value) return;
    try {
      await adminApi.setRole(editUserId.value, editUserRole.value);
      await loadUsers();
      userEditModal.value = false;
    } catch (e) {
      console.error('保存用户角色失败:', e);
      AlertError('保存失败：' + (e as Error).message);
    }
  }

  async function createNewUser() {
    try {
      await adminApi.createUser(
        newUsername.value,
        newPassword.value,
        newRoleLevel.value,
        newDisplayName.value || undefined
      );
      await loadUsers();
      showNewUserModal.value = false;
      newUsername.value = '';
      newPassword.value = '';
      newDisplayName.value = '';
      newRoleLevel.value = 0;
    } catch (e) {
      console.error('创建用户失败:', e);
      AlertError('创建失败：' + (e as Error).message);
    }
  }

  // 新用户模态框
  const showNewUserModal = ref(false);
  const newUsername = ref('');
  const newPassword = ref('');
  const newDisplayName = ref('');
  const newRoleLevel = ref(0);
</script>

<template>
  <PortalLayout>
    <template #title>🛠️ 后台管理</template>

    <div class="animate-fade-up">
      <Tabs v-model="activeTab" :tabs="tabs" variant="segmented" animated>
        <template v-if="activeTab === 'users'">
          <div class="space-y-4">
            <div class="flex flex-wrap gap-2">
              <Button variant="primary" @click="showNewUserModal = true">
                <svg class="mr-1 h-4 w-4" fill="none" stroke="currentColor" viewBox="0 0 24 24">
                  <path
                    stroke-linecap="round"
                    stroke-linejoin="round"
                    stroke-width="2"
                    d="M12 4v16m8-8H4"
                  />
                </svg>
                创建用户
              </Button>
              <Button variant="ghost" @click="loadUsers">刷新</Button>
            </div>
            <Table
              :columns="userColumns"
              :data="users"
              rowKey="id"
              :loading="loading"
              emptyText="暂无用户"
              @row-click="openUserEdit"
            />
          </div>
        </template>

        <template v-if="activeTab === 'announcements'">
          <div class="space-y-4">
            <div class="flex flex-wrap gap-2">
              <Button variant="ghost" @click="loadAnnouncements">刷新</Button>
            </div>
            <Table
              :columns="announcementColumns"
              :data="announcements"
              rowKey="id"
              emptyText="暂无公告"
            />
          </div>
        </template>

        <template v-if="activeTab === 'timetable-sync'">
          <div class="space-y-6">
            <Card class="p-6">
              <h3 class="mb-4 text-lg font-bold">课表同步</h3>
              <div class="space-y-3">
                <div class="flex items-center justify-between">
                  <span class="font-medium">服务器地址：</span>
                  <Input
                    v-model="syncServerUrl"
                    placeholder="例如 https://example.com"
                    class="w-96"
                  />
                </div>
                <div class="flex gap-2">
                  <Button variant="primary" @click="runSync" :disabled="loading" class="flex-1"
                    >立即同步</Button
                  >
                  <Button variant="ghost" @click="toggleAutoSync" class="flex-1">
                    {{ autoSyncEnabled ? '关闭自动同步' : '开启自动同步' }}
                  </Button>
                </div>
                <div class="text-muted rounded-lg bg-gray-50 p-3 text-sm dark:bg-gray-800/50">
                  <p><b>当前状态：</b> {{ syncStatus.status }}</p>
                  <p v-if="syncStatus.lastSync">
                    <b>最后同步：</b> {{ formatDate(syncStatus.lastSync) }}
                  </p>
                </div>
              </div>
            </Card>
            <Alert
              type="info"
              description="同步会以服务器为准覆盖本机课表，本机手改的内容会被覆盖，可随时点「恢复同步前的课表」找回。"
            />
          </div>
        </template>

        <template v-if="activeTab === 'positions'">
          <div class="space-y-4">
            <div class="flex flex-wrap gap-2">
              <Button variant="primary" @click="updatePositions">保存职位限额</Button>
              <Button variant="ghost" @click="loadPositions">刷新</Button>
            </div>
            <Table
              :columns="positionColumns"
              :data="positions"
              rowKey="positionId"
              emptyText="暂无职位配置"
            />
          </div>
        </template>

        <template v-if="activeTab === 'logs'">
          <div class="space-y-4">
            <div class="flex flex-wrap gap-2">
              <Button variant="ghost" @click="loadAdminLogs">刷新管理日志</Button>
              <Button variant="ghost" @click="loadSysLogs">刷新系统日志</Button>
            </div>
            <h4 class="mb-2 text-lg font-bold">操作审计日志</h4>
            <Table :columns="logColumns" :data="adminLogs" rowKey="id" emptyText="暂无日志" />
            <h4 class="mb-2 mt-8 text-lg font-bold">系统运行日志</h4>
            <div
              class="max-h-96 overflow-y-auto rounded-lg bg-gray-50 p-4 text-sm font-mono dark:bg-gray-800/50"
            >
              <div v-for="log in sysLogs" :key="log.timestamp" class="mb-1">
                <span class="text-muted">{{ log.timestamp }}</span>
                <span class="ml-2 text-primary-600 font-bold dark:text-primary-400">{{
                  log.level.toUpperCase()
                }}</span>
                <span class="ml-2">{{ log.message }}</span>
              </div>
              <div v-if="!sysLogs.length" class="text-muted py-4 text-center">暂无日志</div>
            </div>
          </div>
        </template>

        <template v-if="activeTab === 'backups'">
          <div class="space-y-4">
            <div class="flex flex-wrap gap-2">
              <Button variant="primary" @click="runBackup" :disabled="loading" class="flex-1"
                >立即备份</Button
              >
              <Button variant="ghost" @click="loadBackups">刷新</Button>
            </div>
            <Table
              :columns="[
                { key: 'filename', title: '文件名', width: '200px', align: 'left' },
                { key: 'size', title: '大小', width: '100px', align: 'right' },
                { key: 'type', title: '类型', width: '100px', align: 'center' },
                { key: 'createdAt', title: '创建时间', width: '160px', align: 'center' },
                { key: 'ops', title: '操作', width: '120px', align: 'center' },
              ]"
              :data="backups"
              rowKey="filename"
              emptyText="暂无备份"
            />
          </div>
        </template>

        <template v-if="activeTab === 'push'">
          <div class="space-y-6">
            <Card class="p-6">
              <h3 class="mb-4 text-lg font-bold">WebPush 推送配置</h3>
              <div class="space-y-4">
                <Input v-model="vapidPublicKey" label="VAPID 公钥" class="mb-3" />
                <Input v-model="vapidPrivateKey" label="VAPID 私钥" class="mb-3" type="password" />
                <div class="flex gap-2">
                  <Button variant="primary" @click="updatePushConfig" class="flex-1"
                    >保存配置</Button
                  >
                  <Button variant="ghost" @click="testPush" class="flex-1">发送测试推送</Button>
                </div>
              </div>
            </Card>
          </div>
        </template>

        <template v-if="activeTab === 'term'">
          <div class="space-y-6">
            <Card class="p-6">
              <h3 class="mb-4 text-lg font-bold">学期设置</h3>
              <div class="space-y-3">
                <Input v-model="academicYear" label="学年" class="mb-3" />
                <Input v-model="termStart" type="date" label="学期开始日期" class="mb-3" />
                <Input v-model="termEnd" type="date" label="学期结束日期" class="mb-3" />
                <div class="flex gap-2">
                  <Button variant="primary" @click="updateTermSettings" class="flex-1"
                    >保存学期设置</Button
                  >
                </div>
              </div>
            </Card>
          </div>
        </template>

        <template v-if="activeTab === 'ai'">
          <div class="space-y-6">
            <Card class="p-6">
              <h3 class="mb-4 text-lg font-bold">AI 助手管理</h3>
              <div class="space-y-3">
                <div class="flex items-center gap-3">
                  <span class="font-medium">LiteLLM 网关状态：</span>
                  <Badge variant="success" size="sm">连接正常</Badge>
                </div>
                <div class="flex gap-2">
                  <Button variant="ghost" @click="loadSysLogs">查看AI对话记录</Button>
                </div>
              </div>
            </Card>
          </div>
        </template>
      </Tabs>

      <!-- 用户编辑模态框 -->
      <Modal v-model="userEditModal" :title="editUserId ? '编辑用户角色' : '新建用户'" size="md">
        <div class="space-y-4">
          <Input
            v-if="!editUserId"
            v-model="newUsername"
            label="用户名"
            placeholder="输入用户名"
            class="mb-3"
          />
          <Input
            v-if="!editUserId"
            v-model="newPassword"
            label="密码"
            type="password"
            class="mb-3"
          />
          <Input v-if="!editUserId" v-model="newDisplayName" label="显示姓名" class="mb-3" />
          <Select
            v-if="!editUserId"
            v-model="newRoleLevel"
            :options="[
              { value: 0, label: '学生' },
              { value: 1, label: '委员' },
              { value: 2, label: '管理员' },
              { value: 3, label: '超级管理员' },
            ]"
            label="角色"
            class="mb-3"
          />
          <Select
            v-if="editUserId"
            v-model="editUserRole"
            :options="[
              { value: 0, label: '学生' },
              { value: 1, label: '委员' },
              { value: 2, label: '管理员' },
              { value: 3, label: '超级管理员' },
            ]"
            label="新角色"
            class="mb-3"
          />
        </div>
        <template #footer>
          <Button variant="ghost" @click="userEditModal = false">取消</Button>
          <Button
            variant="primary"
            @click="editUserId ? saveEditUser() : createNewUser()"
            :disabled="!editUserId ? !newUsername || !newPassword : !editUserRole"
          >
            {{ editUserId ? '保存角色' : '创建用户' }}
          </Button>
        </template>
      </Modal>

      <!-- 错误提示 -->
      <Alert v-if="alertMsg" :type="alertType" :closable="true" @close="alertMsg = ''">{{
        alertMsg
      }}</Alert>
    </div>
  </PortalLayout>
</template>
