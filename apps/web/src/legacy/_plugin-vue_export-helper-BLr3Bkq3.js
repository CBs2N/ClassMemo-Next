import * as Vue from 'vue'
import { api, withBase, BASE } from '../api/client.js'

export const $ = Vue.createStaticVNode
export const A = Vue.toRef
export const B = Vue.cloneVNode
export const C = Vue.watch
export const D = Vue.unref
export const E = Vue.toRefs
export const F = Vue.Fragment
export const G = Vue.shallowRef
export const H = Vue.defineComponent
export const I = Vue.h
export const J = Vue.provide
export const K = Vue.resolveComponent
export const L = Vue.createVNode
export const M = Vue.withCtx
export const N = Vue.createVNode
export const O = Vue.renderSlot
export const P = withBase
export const Q = Vue.withKeys
export const R = Vue.TransitionGroup
export const S = BASE
export const T = Vue.Teleport
export const U = Vue.withDirectives
export const V = Vue.vModelText
export const W = Vue.vModelDynamic
export const X = Vue.onBeforeMount
export const Y = Vue.resolveDynamicComponent
export const Z = Vue.watchEffect
// 编译块的 __scopeId 等元信息以 [键, 值] 数组传入，必须逐项写入组件对象。
export const _ = (component, extras) => {
  for (const [key, value] of extras) component[key] = value
  return component
}
export const a = Vue.onBeforeUnmount
export const a0 = Vue.vModelCheckbox
export const a1 = Vue.vShow
export const b = Vue.openBlock
export const c = Vue.createElementBlock
export const d = Vue.createVNode
export const e = Vue.createCommentVNode
export const f = Vue.normalizeStyle
export const g = Vue.createTextVNode
export const h = Vue.renderList
export const i = Vue.nextTick
export const j = api
export const k = Vue.computed
export const l = Vue.createApp
export const m = Vue.markRaw
export const n = Vue.normalizeClass
export const o = Vue.onMounted
export const p = Vue.effectScope
export const q = Vue.provide
// 子组件要从父组件取回调时必须用 inject；provide 返回 undefined，误用会报 "X is not a function"
export const q0 = Vue.inject
export const r = Vue.ref
export const s = Vue.hasInjectionContext
export const t = Vue.toDisplayString
export const u = Vue.isRef
export const v = Vue.isReactive
export const w = Vue.withModifiers
export const x = Vue.toRaw
export const y = Vue.getCurrentScope
export const z = Vue.onScopeDispose
