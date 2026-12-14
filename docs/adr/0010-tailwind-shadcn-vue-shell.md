# ADR-0010：界面外壳采用 Tailwind CSS 与 shadcn-vue

- 状态：接受
- 日期：2026-12-13

## 背景

界面原先是一个长页面，设备连接、截图、坐标检查、校准、任务控制和通知设置全部排在一起，日常运行和一次性校准没有区分。重构分三步：拆分 `App.vue`（已完成）、改为分视图布局、统一视觉样式。后两步需要一套可访问的基础组件（标签页、按钮、对话框等），手写成本高。

## 决策

采用 Tailwind CSS 4（`@tailwindcss/vite`）和 shadcn-vue。shadcn-vue 的组件源码复制到 `src/components/ui/`，底层是 Reka UI。

外壳（顶部栏、左侧导航、四个视图容器）用这套组件编写。四个视图是 Reka UI 的纵向标签页，所有视图内容始终挂载，只切换显示；设备画面面板由前三个视图共用，放在标签页内容之外，用 `v-show` 隐藏。

过渡期内原有面板继续使用 `src/styles.css` 中的类：

- 不引入 Tailwind 的 Preflight，因为原有面板依赖浏览器默认样式。重置只作用于带 `data-slot` 的 shadcn-vue 元素。
- Tailwind 的颜色直接映射到原有的 CSS 变量，明暗主题仍由 `prefers-color-scheme` 切换，两套写法共用同一组颜色。
- Tailwind 只扫描 `src/`，避免从文档和脚本里的普通单词生成工具类，与原有类名相撞。
- 生成的 `Input` 和 `NativeSelect` 用被动模式的 `useVModel`，值要到下一个更新周期才写回，元素上的 `@change` 处理函数会读到旧值。这两个组件改用 `defineModel` 同步更新。
- 原有的全局 `button`、`input`、`select` 规则（字体、焦点、尺寸和边框）不在任何层内，会压过工具类，所以用 `:where(:not([data-slot]))` 排除 shadcn-vue 的按钮、输入框和下拉框。

## 取舍

- 新增运行时依赖 `reka-ui`、`@vueuse/core`、`class-variance-authority`、`clsx`、`tailwind-merge`，以及构建依赖 `tailwindcss`、`@tailwindcss/vite`。它们都打包进桌面程序，运行时不访问网络。
- 过渡期同时存在两套样式写法。统一视觉样式的那一步把面板逐个迁移后，再引入 Preflight 并删掉上面三条过渡规则。
- 所有视图始终挂载，是为了保留未保存的表单输入和实时预览的画布；代价是首次渲染包含全部面板，与改动前相同。
- 活动配置的选择和管理仍在“运行”视图的任务控制里，读取挑战券仍在“校准”视图的挑战券门禁里。按用途拆分这两张卡片留给后续改动。
