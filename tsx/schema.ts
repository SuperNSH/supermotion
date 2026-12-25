import { isColor } from "./color-parse";

type Json = null | boolean | number | string | Json[] | { [key: string]: Json };

type JsonObject = { [key: string]: Json };

type Read<T> = (value: unknown, path: string, partial?: boolean) => T;

type Common<T> = {
  readonly default?: T;
  readonly description?: string;
};

type StringOptions = Common<string> & {
  readonly minLength?: number;
  readonly maxLength?: number;
  readonly multiline?: boolean;
  readonly rows?: number;
};
type TextareaOptions = Omit<StringOptions, "multiline">;
type NumberOptions = Common<number> & { readonly min?: number; readonly max?: number; readonly integer?: boolean };
type ArrayOptions<T> = Common<T[]> & { readonly minItems?: number; readonly maxItems?: number };

export interface SchemaType<T, Optional extends boolean = false> {
  readonly optional: Optional;
  readonly fallback: { readonly value: T } | undefined;
  parse(value: unknown, path?: string, partial?: boolean): T;
  fill(value: unknown): unknown;
  describe(): JsonObject;
}

interface FieldShape {
  readonly optional: boolean;
  describe(): JsonObject;
}

export type ObjectFields = { readonly [key: string]: FieldShape };

type OptionalKeys<F extends ObjectFields> = {
  [K in keyof F]-?: F[K] extends { readonly optional: true } ? K : never;
}[keyof F];

type Infer<S> = S extends SchemaType<infer T, boolean> ? T : never;

export type SchemaValue<F extends ObjectFields> = {
  [K in Exclude<keyof F, OptionalKeys<F>>]: Infer<F[K]>;
} & {
  [K in OptionalKeys<F>]?: Infer<F[K]>;
};

const DEFAULT_PATH = "props";

function show(value: unknown): string {
  if (value === null) return "null";
  if (value === undefined) return "nothing";
  if (typeof value === "string") return JSON.stringify(value.length > 60 ? `${value.slice(0, 57)}...` : value);
  if (Array.isArray(value)) return "an array";
  if (typeof value === "object") return "an object";
  return String(value);
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function isSchemaType(value: unknown): value is SchemaType<unknown, boolean> {
  return isRecord(value) && typeof value.parse === "function" && typeof value.describe === "function";
}

function checkOptions(label: string, options: unknown): void {
  if (!isRecord(options)) throw new Error(`${label} takes an options object, got ${show(options)}`);
  if (options.description !== undefined && typeof options.description !== "string") {
    throw new Error(`${label} description must be a string, got ${show(options.description)}`);
  }
}

function checkWholeCount(label: string, name: string, count: number | undefined): void {
  if (count !== undefined && (!Number.isInteger(count) || count < 0)) {
    throw new Error(`${label} ${name} must be a whole number of at least 0, got ${show(count)}`);
  }
}

function checkRange(label: string, min: number | undefined, max: number | undefined): void {
  if (min !== undefined && max !== undefined && min > max) {
    throw new Error(`${label} minimum ${min} is above the maximum ${max}`);
  }
}

function rangeText(min: number | undefined, max: number | undefined): string {
  if (min !== undefined && max !== undefined) return `between ${min} and ${max}`;
  if (min !== undefined) return `at least ${min}`;
  return `at most ${max}`;
}

function checkDefault<T>(label: string, read: Read<T>, value: T): T {
  try {
    return read(value, `${label} default`);
  } catch (error) {
    throw new Error(`${label} default is not valid: ${error instanceof Error ? error.message : String(error)}`);
  }
}

function present(entries: { [key: string]: Json | undefined }): JsonObject {
  const kind: JsonObject = {};
  for (const [key, value] of Object.entries(entries)) {
    if (value !== undefined) kind[key] = value;
  }
  return kind;
}

function build<T>(
  label: string,
  kind: JsonObject,
  read: Read<T>,
  common: Common<T>,
  fill: (value: unknown) => unknown = (value) => value,
): SchemaType<T, false> {
  const fallback = common.default === undefined ? undefined : { value: checkDefault(label, read, common.default) };
  const description = common.description;
  return {
    optional: false,
    fallback,
    parse: (value: unknown, path: string = DEFAULT_PATH, partial = false): T => read(value, path, partial),
    fill,
    describe: (): JsonObject => ({
      ...kind,
      ...(description === undefined ? {} : { description }),
      ...(fallback === undefined ? {} : { default: fallback.value as Json }),
    }),
  };
}

function stringSchema(options: StringOptions = {}, label = "Schema.string"): SchemaType<string> {
  checkOptions(label, options);
  const { minLength, maxLength, multiline, rows } = options;
  checkWholeCount(label, "minLength", minLength);
  checkWholeCount(label, "maxLength", maxLength);
  checkRange(label, minLength, maxLength);
  if (multiline !== undefined && typeof multiline !== "boolean") {
    throw new Error(`${label} multiline must be true or false, got ${show(multiline)}`);
  }
  if (rows !== undefined && (!Number.isInteger(rows) || rows < 1)) {
    throw new Error(`${label} rows must be a whole number of at least 1, got ${show(rows)}`);
  }
  const lines = multiline === true || rows !== undefined ? true : undefined;
  const read: Read<string> = (value, path) => {
    if (typeof value !== "string") throw new Error(`${path} must be a string, got ${show(value)}`);
    if (minLength !== undefined && value.length < minLength) {
      throw new Error(`${path} must be at least ${minLength} characters long, got ${show(value)}`);
    }
    if (maxLength !== undefined && value.length > maxLength) {
      throw new Error(`${path} must be at most ${maxLength} characters long, got ${value.length}`);
    }
    return value;
  };
  return build(label, present({ type: "string", minLength, maxLength, multiline: lines, rows }), read, options);
}

function textareaSchema(options: TextareaOptions = {}): SchemaType<string> {
  return stringSchema({ ...options, multiline: true }, "Schema.textarea");
}

function numberSchema(options: NumberOptions = {}): SchemaType<number> {
  const label = "Schema.number";
  checkOptions(label, options);
  const { min, max, integer = false } = options;
  for (const [name, bound] of [["min", min], ["max", max]] as const) {
    if (bound !== undefined && !Number.isFinite(bound)) {
      throw new Error(`${label} ${name} must be a finite number, got ${show(bound)}`);
    }
  }
  checkRange(label, min, max);
  const read: Read<number> = (value, path) => {
    if (typeof value !== "number" || !Number.isFinite(value)) {
      throw new Error(`${path} must be a finite number, got ${show(value)}`);
    }
    if (integer && !Number.isInteger(value)) throw new Error(`${path} must be a whole number, got ${value}`);
    if ((min !== undefined && value < min) || (max !== undefined && value > max)) {
      throw new Error(`${path} must be ${rangeText(min, max)}, got ${value}`);
    }
    return value;
  };
  return build(
    label,
    present({ type: "number", min, max, integer }),
    read,
    options,
  );
}

function booleanSchema(options: Common<boolean> = {}): SchemaType<boolean> {
  checkOptions("Schema.boolean", options);
  const read: Read<boolean> = (value, path) => {
    if (typeof value !== "boolean") throw new Error(`${path} must be true or false, got ${show(value)}`);
    return value;
  };
  return build("Schema.boolean", { type: "boolean" }, read, options);
}

function enumSchema<V extends string>(values: readonly V[], options: Common<V> = {}): SchemaType<V> {
  const label = "Schema.enum";
  checkOptions(label, options);
  if (!Array.isArray(values) || values.length === 0) {
    throw new Error(`${label} takes a non-empty array of strings, got ${show(values)}`);
  }
  for (const value of values) {
    if (typeof value !== "string") throw new Error(`${label} values must be strings, got ${show(value)}`);
  }
  if (new Set(values).size !== values.length) throw new Error(`${label} values must be distinct`);
  const read: Read<V> = (value, path) => {
    if (typeof value !== "string" || !values.includes(value as V)) {
      const allowed = values.map((choice) => JSON.stringify(choice)).join(", ");
      throw new Error(`${path} must be one of ${allowed}, got ${show(value)}`);
    }
    return value as V;
  };
  return build(label, { type: "enum", values: [...values] }, read, options);
}

function colorSchema(options: Common<string> = {}): SchemaType<string> {
  checkOptions("Schema.color", options);
  const read: Read<string> = (value, path) => {
    if (typeof value !== "string" || !isColor(value)) {
      throw new Error(`${path} must be a CSS color such as #38bdf8, rgb(56 189 248) or tomato, got ${show(value)}`);
    }
    return value;
  };
  return build("Schema.color", { type: "color" }, read, options);
}

function arraySchema<T>(item: SchemaType<T, false>, options: ArrayOptions<T> = {}): SchemaType<T[]> {
  const label = "Schema.array";
  checkOptions(label, options);
  if (!isSchemaType(item)) throw new Error(`${label} takes an item schema such as Schema.string(), got ${show(item)}`);
  const { minItems, maxItems } = options;
  checkWholeCount(label, "minItems", minItems);
  checkWholeCount(label, "maxItems", maxItems);
  checkRange(label, minItems, maxItems);
  const read: Read<T[]> = (value, path) => {
    if (!Array.isArray(value)) throw new Error(`${path} must be an array, got ${show(value)}`);
    if (minItems !== undefined && value.length < minItems) {
      throw new Error(`${path} must have at least ${minItems} items, got ${value.length}`);
    }
    if (maxItems !== undefined && value.length > maxItems) {
      throw new Error(`${path} must have at most ${maxItems} items, got ${value.length}`);
    }
    return value.map((element, index) => item.parse(element, `${path}[${index}]`));
  };
  return build(
    label,
    present({ type: "array", items: item.describe(), minItems, maxItems }),
    read,
    options,
    (value) => (Array.isArray(value) ? value.map((element) => item.fill(element)) : value),
  );
}

function objectSchema<F extends ObjectFields>(fields: F, options: Common<SchemaValue<F>> = {}): SchemaType<SchemaValue<F>> {
  const label = "Schema.object";
  checkOptions(label, options);
  if (!isRecord(fields)) throw new Error(`${label} takes an object of Schema.* fields, got ${show(fields)}`);
  const schemas: Record<string, SchemaType<unknown, boolean>> = {};
  const properties: JsonObject = {};
  for (const name of Object.keys(fields)) {
    const field: unknown = fields[name];
    if (!isSchemaType(field)) throw new Error(`${label} field ${name} is not a Schema.* value, got ${show(field)}`);
    schemas[name] = field;
    properties[name] = { ...field.describe(), required: !field.optional && field.fallback === undefined };
  }
  const withDefaults = (value: Record<string, unknown>): Record<string, unknown> => {
    const out = { ...value };
    for (const [name, field] of Object.entries(schemas)) {
      if (value[name] !== undefined && value[name] !== null) out[name] = field.fill(value[name]);
      else if (field.fallback !== undefined) out[name] = field.fallback.value;
      else if (field.optional) delete out[name];
    }
    return out;
  };
  const read: Read<SchemaValue<F>> = (value, path, partial) => {
    if (!isRecord(value)) throw new Error(`${path} must be an object, got ${show(value)}`);
    const out = withDefaults(value);
    for (const [name, field] of Object.entries(schemas)) {
      const fieldPath = `${path}.${name}`;
      if (out[name] !== undefined && out[name] !== null) out[name] = field.parse(out[name], fieldPath);
      else if (!field.optional && !partial) throw new Error(`${fieldPath} is required`);
    }
    return out as SchemaValue<F>;
  };
  return build(label, { type: "object", fields: properties }, read, options, (value) =>
    isRecord(value) ? withDefaults(value) : value,
  );
}

function optionalSchema<T>(inner: SchemaType<T, false>): SchemaType<T | undefined, true> {
  const label = "Schema.optional";
  if (!isSchemaType(inner)) throw new Error(`${label} takes a Schema.* value, got ${show(inner)}`);
  if (inner.fallback !== undefined) {
    throw new Error(`${label} cannot wrap a field with a default: a missing optional field has no value`);
  }
  return {
    optional: true,
    fallback: undefined,
    parse: (value: unknown, path: string = DEFAULT_PATH): T | undefined =>
      value === undefined ? undefined : inner.parse(value, path),
    fill: (value: unknown): unknown => inner.fill(value),
    describe: (): JsonObject => inner.describe(),
  };
}

export const Schema = {
  string: stringSchema,
  textarea: textareaSchema,
  number: numberSchema,
  boolean: booleanSchema,
  enum: enumSchema,
  color: colorSchema,
  array: arraySchema,
  object: objectSchema,
  optional: optionalSchema,
};
