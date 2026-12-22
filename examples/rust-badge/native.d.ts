declare module "motion-badge/native" {
  import type { JSX } from "nsh";

  export function Badge(props: { label: string }): JSX.Element;
}
