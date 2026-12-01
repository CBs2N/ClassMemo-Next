// 课程状态计算 —— 与桌面端 Rust 实现（commands/schedule.rs）保持同一套规则
// 服务端 /api/today、/api/timetable/state 统一走这里，避免前后端结论不一致。

const WEEK_LABELS = ['周一', '周二', '周三', '周四', '周五', '周六', '周日'];

function parseMinutes(value) {
  const match = /^(\d{1,2}):(\d{2})/.exec(String(value ?? ''));
  if (!match) return null;
  const hour = Number(match[1]);
  const minute = Number(match[2]);
  if (hour > 23 || minute > 59) return null;
  return hour * 60 + minute;
}

function formatRemaining(minutes) {
  if (minutes <= 0) return '';
  if (minutes > 60) return `${Math.floor(minutes / 60)}小时${minutes % 60}分`;
  return `${minutes}分`;
}

function weekdayOf(date) {
  const day = date.getDay();
  return day === 0 ? 7 : day;
}

function readField(entry, snakeKey, camelKey) {
  return entry[snakeKey] !== undefined ? entry[snakeKey] : entry[camelKey];
}

function periodKind(entry) {
  return String(readField(entry, 'kind', 'kind') || 'class');
}

function statusOf(kind) {
  const map = {
    class: ['class', '上课中'],
    break: ['break', '课间'],
    exercise: ['break', '眼保健操'],
    activity: ['break', '活动'],
    selfStudy: ['break', '自习'],
  };
  return map[kind] || ['class', '上课中'];
}

/**
 * @param {Array<object>} entries 课表（兼容 day_of_week/start_time 与 dayOfWeek/start 两种写法）
 * @param {{simulateDay?: number}} options simulateDay：1-5 模拟周几，0/其它=真实星期
 * @param {Date} now
 */
export function computeCourseState(entries, options = {}, now = new Date()) {
  const simulateDay = Math.min(Math.max(Number(options.simulateDay) || 0, 0), 7);
  const actualWeekday = weekdayOf(now);
  const weekday = simulateDay >= 1 && simulateDay <= 5 ? simulateDay : actualWeekday;
  const weekLabel = WEEK_LABELS[weekday - 1] || '';

  const simPrefix =
    simulateDay >= 1 && simulateDay <= 5 && simulateDay !== actualWeekday
      ? `模拟${WEEK_LABELS[simulateDay - 1]} · `
      : '';

  const nowMinutes = now.getHours() * 60 + now.getMinutes();
  const today = (Array.isArray(entries) ? entries : []).filter(
    (entry) => Number(readField(entry, 'day_of_week', 'dayOfWeek')) === weekday
  );

  if (!today.length) {
    return {
      currentName: '今日无课',
      currentTime: '',
      remainingText: '',
      nextClassText: '',
      progress: 0,
      statusKey: 'none',
      statusLabel: '无课',
      tooltipText: `${weekLabel} ${String(now.getHours()).padStart(2, '0')}:${String(now.getMinutes()).padStart(2, '0')}\n今天没有课表`,
      simPrefix,
    };
  }

  const lessons = today
    .map((entry) => ({
      entry,
      start: parseMinutes(readField(entry, 'start_time', 'start')),
      end: parseMinutes(readField(entry, 'end_time', 'end')),
    }))
    .filter((item) => item.start !== null && item.end !== null)
    .sort((a, b) => a.start - b.start);

  const current = lessons.find((item) => nowMinutes >= item.start && nowMinutes < item.end);
  const next = lessons.find((item) => item.start > nowMinutes);

  if (current) {
    const { entry, start, end } = current;
    const total = Math.max(end - start, 1);
    const remaining = end - nowMinutes;
    const [statusKey, statusLabel] = statusOf(periodKind(entry));
    const name = String(readField(entry, 'name', 'name') || '');
    const startText = readField(entry, 'start_time', 'start');
    const endText = readField(entry, 'end_time', 'end');

    return {
      currentName: remaining <= 5 && name.includes('大课间') ? '眼保健操' : name,
      currentTime: `${startText}-${endText}`,
      remainingText: formatRemaining(remaining),
      nextClassText: next
        ? `下一节 · ${readField(next.entry, 'name', 'name')}  ${readField(next.entry, 'start_time', 'start')}`
        : '今日课程已结束',
      progress: Math.min(Math.max(1 - remaining / total, 0), 1),
      statusKey,
      statusLabel,
      tooltipText: `${weekLabel}  ${now.toTimeString().slice(0, 5)}\n当前：${name}（${startText}-${endText}）\n剩余：${Math.max(remaining, 0)} 分钟\n下一节：${
        next ? `${readField(next.entry, 'name', 'name')} ${readField(next.entry, 'start_time', 'start')}` : '无'
      }`,
      simPrefix,
    };
  }

  if (next) {
    const startText = readField(next.entry, 'start_time', 'start');
    const name = readField(next.entry, 'name', 'name');
    return {
      currentName: '课前',
      currentTime: startText,
      remainingText: formatRemaining(next.start - nowMinutes),
      nextClassText: `下一节 · ${name}  ${startText}`,
      progress: 0,
      statusKey: 'before',
      statusLabel: '课前',
      tooltipText: `${weekLabel}  ${now.toTimeString().slice(0, 5)}\n下一节：${name} ${startText}`,
      simPrefix,
    };
  }

  return {
    currentName: '已放学',
    currentTime: '',
    remainingText: '',
    nextClassText: '今日课程已结束',
    progress: 1,
    statusKey: 'done',
    statusLabel: '放学',
    tooltipText: `${weekLabel}  ${now.toTimeString().slice(0, 5)}\n今日课程已结束`,
    simPrefix,
  };
}
