export type Ground = { base: string; tint: string; floor: string };
export type Paper = "rays" | "ruled" | "chalk" | "dots" | "plain";
export type StickStyle = {
  id: string;
  ink: string;
  skin: string;
  eye: string;
  pupil: string;
  line: number;
  wobble: number;
  framesPerWobble: number;
  paper: Paper;
  grounds: Ground[];
  splat: [string, string];
  flash: string;
  card: string;
  cardInk: string;
  accent: string;
  hero: string;
  candy: [string, string, string, string, string];
  display: string;
  body: string;
};

const shared = { framesPerWobble: 3, display: "Oswald", body: "Space Grotesk" };

export const STICK_STYLES = {
  "pop-panel": {
    ...shared, id: "pop-panel", ink: "#17121F", skin: "#FFF8EA", eye: "#FFFFFF", pupil: "#17121F", line: 14, wobble: 2.4, paper: "rays",
    grounds: [
      { base: "#FFC93C", tint: "#FFD766", floor: "#F08A2B" },
      { base: "#3CCFBB", tint: "#62DDCB", floor: "#1B9C96" },
      { base: "#93B7FF", tint: "#ADC9FF", floor: "#5277DB" },
      { base: "#D9D0F2", tint: "#E5DEF7", floor: "#A08FD0" },
    ],
    splat: ["#E6212B", "#F2682C"], flash: "#FFE23B", card: "#FFF8EA", cardInk: "#17121F", accent: "#E6212B",
    hero: "#F2682C", candy: ["#EF3E36", "#FFD02E", "#37B34A", "#2D7FF0", "#B04FE0"],
  },
  notebook: {
    ...shared, id: "notebook", ink: "#1F3A93", skin: "#FFFFFF", eye: "#FFFFFF", pupil: "#1F3A93", line: 9, wobble: 3.4, paper: "ruled",
    grounds: [{ base: "#FBFAF3", tint: "#B9D3EE", floor: "#F1EEDF" }],
    splat: ["#D7263D", "#1F3A93"], flash: "#FFE66B", card: "#FFF3A6", cardInk: "#1F3A93", accent: "#D7263D",
    hero: "#FFD84D", candy: ["#D7263D", "#FFD84D", "#3FA66B", "#4E8FE0", "#9A6BD0"],
  },
  chalkboard: {
    ...shared, id: "chalkboard", ink: "#F4F1E6", skin: "#2B4A3F", eye: "#2B4A3F", pupil: "#F4F1E6", line: 11, wobble: 3.8, paper: "chalk",
    grounds: [{ base: "#2B4A3F", tint: "#3A5D50", floor: "#223B32" }],
    splat: ["#FF9AA2", "#FFD97A"], flash: "#FFE58A", card: "#223B32", cardInk: "#F4F1E6", accent: "#C8553D",
    hero: "#E58A5B", candy: ["#FF9AA2", "#FFE58A", "#A8DDB5", "#9CC9F0", "#CDB4F0"],
  },
  noir: {
    ...shared, id: "noir", ink: "#0C0C0E", skin: "#FFFFFF", eye: "#FFFFFF", pupil: "#0C0C0E", line: 15, wobble: 1.6, paper: "rays",
    grounds: [
      { base: "#D9D9D6", tint: "#E9E9E6", floor: "#8E8E8C" },
      { base: "#B4B4B2", tint: "#C6C6C4", floor: "#6D6D6B" },
    ],
    splat: ["#D90429", "#0C0C0E"], flash: "#FFFFFF", card: "#FFFFFF", cardInk: "#0C0C0E", accent: "#D90429",
    hero: "#FFFFFF", candy: ["#D90429", "#FFFFFF", "#8E8E8C", "#D9D9D6", "#4A4A4C"],
  },
  riso: {
    ...shared, id: "riso", ink: "#1D2A6D", skin: "#FFF6E9", eye: "#FFF6E9", pupil: "#1D2A6D", line: 13, wobble: 2.8, paper: "dots",
    grounds: [
      { base: "#FFF0DC", tint: "#FF8FA0", floor: "#FF6F84" },
      { base: "#FFF0DC", tint: "#7FC8C2", floor: "#3FA79F" },
    ],
    splat: ["#FF4F6B", "#1D2A6D"], flash: "#FFD94A", card: "#FFF6E9", cardInk: "#1D2A6D", accent: "#FF4F6B",
    hero: "#FF8FA0", candy: ["#FF4F6B", "#FFD94A", "#7FC8C2", "#4A5BB5", "#FFB3BE"],
  },
} satisfies Record<string, StickStyle>;

export type StickStyleId = keyof typeof STICK_STYLES;
