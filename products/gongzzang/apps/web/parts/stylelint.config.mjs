// 공짱의 부품도 색, 글자 크기, 모서리, 움직임은 토큰으로만 적는다. 웹에만 있는 화면이라 속성은 가리지 않는다.
import base from "@perfectory/ui/stylelint";

const { "property-allowed-list": _, ...rules } = base.rules;

export default {
  rules: {
    ...rules,
    "selector-pseudo-class-allowed-list": ["not", "active", "hover", "focus-visible"],
    "selector-pseudo-element-allowed-list": [],
  },
};
