import { mount } from '@vue/test-utils'
import { describe, expect, it } from 'vitest'
import { defineComponent, nextTick, ref } from 'vue'

import Input from './Input.vue'

describe('Input', () => {
  it('shows the model again when a parent listener rejects the typed value', async () => {
    const wrapper = mount(defineComponent({
      components: { UiInput: Input },
      setup() {
        const value = ref(5)
        const clamp = () => { if (value.value > 5) value.value = 5 }
        return { value, clamp }
      },
      template: '<UiInput v-model.number="value" type="number" @input="clamp" />',
    }))
    const input = wrapper.get('input')

    await input.setValue('9')
    await nextTick()

    expect(input.element.value).toBe('5')
  })

  it('leaves the text alone while an input method is composing', async () => {
    const wrapper = mount(defineComponent({
      components: { UiInput: Input },
      setup: () => ({ value: ref('') }),
      template: '<UiInput v-model="value" />',
    }))
    const input = wrapper.get('input')

    await input.trigger('compositionstart')
    input.element.value = 'jie'
    input.element.dispatchEvent(new InputEvent('input', { bubbles: true, isComposing: true }))
    await nextTick()
    await nextTick()

    expect(input.element.value).toBe('jie')
  })
})
