<script setup lang="ts">
import type { HTMLAttributes } from "vue"
import { nextTick } from "vue"
import { cn } from "@/lib/utils"

const props = defineProps<{
  class?: HTMLAttributes["class"]
}>()

// defineModel instead of the generated passive useVModel: the bound ref must be updated before
// the element's other input/change listeners run.
// With v-model.number an emptied field (or text the browser reports as empty because it is not a
// number) becomes null, not "": a bound number must never hold a string.
const [modelValue, modifiers] = defineModel<string | number | null, "number">({
  set: (value) => (modifiers.number && value === "" ? null : value),
})

// When a parent listener corrects the value back to what the prop already was (for example a
// clamp on @input), the prop does not change and this component does not re-render, so the
// element would keep showing the rejected text. Compare as Vue's own v-model does and rewrite it.
// Skipped while an IME is composing: v-model has not written the model yet.
function syncElement(event: Event) {
  if ("isComposing" in event && event.isComposing) return
  const element = event.target as HTMLInputElement
  void nextTick(() => {
    const value = modelValue.value ?? ""
    const parsed = Number.parseFloat(element.value)
    const shown = element.type === "number" && !Number.isNaN(parsed) ? parsed : element.value
    if (shown !== value && element.value !== String(value)) element.value = String(value)
  })
}
</script>

<template>
  <input
    v-model="modelValue"
    data-slot="input"
    @input="syncElement"
    :class="cn(
      'file:text-foreground placeholder:text-muted-foreground selection:bg-primary selection:text-primary-foreground dark:bg-input/30 border-input h-9 w-full min-w-0 rounded-md border bg-transparent px-3 py-1 text-base shadow-xs transition-[color,box-shadow] outline-none file:inline-flex file:h-7 file:border-0 file:bg-transparent file:text-sm file:font-medium disabled:pointer-events-none disabled:cursor-not-allowed disabled:opacity-50 md:text-sm',
      'focus-visible:border-ring focus-visible:ring-ring/50 focus-visible:ring-3',
      'aria-invalid:ring-destructive/20 dark:aria-invalid:ring-destructive/40 aria-invalid:border-destructive',
      props.class,
    )"
  >
</template>
