"""Generate transport declarations and root metadata without running a product.

Mechanism slices and the versioned closed V15 contract profiles use the same
finite declaration compiler. No hardware, process launch or compiler invocation.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import math
import re
import sys
from pathlib import Path

PROJECT = Path(__file__).resolve().parents[4]
TRANSPORT = Path(__file__).resolve().parents[1]
PRIMITIVES = {"i32": ("int", "i32"), "i64": ("long", "i64"), "u8": ("byte", "u8"), "u32": ("uint", "u32"), "u64": ("ulong", "u64"),
              "f64": ("double", "f64"), "guid": ("Guid", "TransportGuid"),
              "datetime_offset": ("DateTimeOffset", "String"),
              "bool": ("bool", "bool"), "string": ("string", "String")}
IDENTIFIER = re.compile(r"[A-Z][A-Za-z0-9]*\Z")


def require(condition: bool, message: str) -> None:
    if not condition:
        raise ValueError(message)


def keys(value: dict, required: set[str], optional: set[str] = frozenset()) -> None:
    require(isinstance(value, dict), "Expected declaration object")
    require(required <= value.keys() and value.keys() <= required | optional,
            f"Invalid declaration keys: expected {sorted(required)}, got {sorted(value)}")


def unique_object(pairs: list[tuple[str, object]]) -> dict:
    result = {}
    for key, value in pairs:
        require(key not in result, f"Duplicate declaration key: {key}")
        result[key] = value
    return result


def identifier(value: str) -> str:
    require(isinstance(value, str) and IDENTIFIER.fullmatch(value) is not None,
            f"Invalid identifier: {value!r}")
    return value


def snake(value: str) -> str:
    return re.sub(r"(?<!^)(?=[A-Z])", "_", value).lower()


def digest(value: bytes) -> str:
    return hashlib.sha256(value).hexdigest()


def reject_constant(value: str):
    raise ValueError(f"Invalid JSON number: {value}")


def literal(value: object, language: str) -> str:
    if value is None:
        return "null" if language == "cs" else "None"
    if isinstance(value, bool):
        return "true" if value else "false"
    if type(value) is int:
        return str(value)
    if type(value) is float and math.isfinite(value):
        return repr(value)
    if isinstance(value, str):
        if language == "cs":
            return json.dumps(value, ensure_ascii=True)
        escaped = "".join({"\\": "\\\\", '"': '\\"', "\n": "\\n", "\r": "\\r", "\t": "\\t"}.get(
            char, f"\\u{{{ord(char):x}}}" if ord(char) < 32 else char) for char in value)
        return '"' + escaped + '"'
    raise ValueError(f"Unsupported literal: {value!r}")


class Generator:
    def __init__(self, schema: dict):
        keys(schema, {"format_version", "profile", "coverage", "complete_transport", "namespace",
                      "constants", "enums", "rules", "records"}, {"unions", "roots"})
        require(type(schema["format_version"]) is int and schema["format_version"] == 1, "Unsupported schema format")
        self.full = schema["coverage"] == "transport"
        require(schema["coverage"] in {"mechanism-slice", "transport"} and
                type(schema["complete_transport"]) is bool and schema["complete_transport"] == self.full,
                "Coverage/completeness mismatch")
        require((schema.get("roots") == ["PanelFrame", "PanelRequest"]) if self.full else "roots" not in schema,
                "Complete transport requires exactly the two ordered wire roots")
        profiles = {"V15Contract1": (15, 1), "V15Contract2": (15, 2), "V15VisualBoundary1": (15, 2)}
        require(schema["profile"] in profiles, "Unsupported profile")
        require(schema["namespace"] == "OpenRevo.ResidentProtocol", "Unsupported namespace")
        self.schema = schema
        self.constants = self.named(schema["constants"])
        self.enums = self.named(schema["enums"])
        self.records = self.named(schema["records"])
        self.rules = self.named(schema["rules"])
        self.unions = self.named(schema.get("unions", []))
        require(not set(self.constants).intersection({"Profile", "TransportSchemaDigest", "TransportGeneratorDigest"}), "Reserved protocol constant")
        for constant in self.constants.values():
            keys(constant, {"name", "type", "value"})
            value, typ = constant["value"], constant["type"]
            require(typ in {"i32", "string", "string[]"}, "Unsupported constant type")
            require((type(value) is int and -(2**31) <= value < 2**31) if typ == "i32" else
                    isinstance(value, str) if typ == "string" else
                    isinstance(value, list) and bool(value) and all(isinstance(v, str) and v for v in value) and len(set(value)) == len(value), "Invalid constant")
        names = list(self.enums) + list(self.records) + list(self.unions)
        require(len(names) == len(set(names)) and "TransportGuid" not in names, "Duplicate or reserved type name")
        for enum in self.enums.values():
            keys(enum, {"name", "values"})
            require(isinstance(enum["values"], dict) and enum["values"], "Empty enum")
            for name, value in enum["values"].items():
                identifier(name)
                require(type(value) is int and -(2**31) <= value < 2**31, "Enum is not i32")
            require(len(set(enum["values"].values())) == len(enum["values"]), "Enum aliases unsupported")
        for record in self.records.values():
            keys(record, {"name", "fields"}, {"valid", "base", "computed", "constants", "methods"})
            self.fields(record["fields"])
            member_names = [field["name"] for field in record["fields"]]
            if "valid" in record or "base" in record: member_names.append("Valid")
            for computed in self.named(record.get("computed", [])).values():
                keys(computed, {"name", "value"}, {"access"})
                require(computed.get("access", "public") in {"public", "private"}, "Invalid computed access")
                member_names.append(computed["name"])
            for constant in self.named(record.get("constants", [])).values():
                keys(constant, {"name", "type", "constant"})
                reference = identifier(constant["constant"])
                require(reference in self.constants and constant["type"] == self.constants[reference]["type"], "Member constant type/source mismatch")
                member_names.append(constant["name"])
            for method in self.named(record.get("methods", [])).values():
                keys(method, {"name", "rule", "parameter_names"})
                rule_name = identifier(method["rule"])
                require(rule_name in self.rules and isinstance(method["parameter_names"], dict), "Unknown member rule")
                require(set(method["parameter_names"]) == {p["name"] for p in self.rules[rule_name]["parameters"]}, "Member rule parameter mismatch")
                require(all(isinstance(n, str) and re.fullmatch(r"[A-Za-z_][A-Za-z0-9_]*", n) for n in method["parameter_names"].values()), "Invalid member parameter name")
                require(len(set(method["parameter_names"].values())) == len(method["parameter_names"]), "Duplicate member parameters")
                member_names.append(method["name"])
            require(len(member_names) == len(set(member_names)), "Duplicate record member")
            computed = self.named(record.get("computed", []))
            def references(value):
                if isinstance(value, dict):
                    if "check" in value: yield identifier(value["check"])
                    for part in value.values(): yield from references(part)
                elif isinstance(value, list):
                    for part in value: yield from references(part)
            edges = {name: set(references(item["value"])) for name, item in computed.items()}
            require(all(ref in computed for refs in edges.values() for ref in refs), "Unknown computed check")
            def visit(name, active, done):
                require(name not in active, "Computed check cycle")
                if name in done: return
                for ref in edges[name]: visit(ref, active | {name}, done)
                done.add(name)
            done = set()
            for name in computed: visit(name, set(), done)
        variants = set()
        for union in self.unions.values():
            keys(union, {"name", "discriminator", "variants"})
            identifier(union["discriminator"])
            require(isinstance(union["variants"], list) and union["variants"], "Union must be closed and nonempty")
            tags = set()
            for variant in union["variants"]:
                keys(variant, {"type", "tag"})
                name, tag = variant["type"], variant["tag"]
                require(name in self.records and name not in variants, "Unknown or multiply owned union variant")
                require(isinstance(tag, str) and tag and not any(ord(c) < 32 for c in tag) and tag not in tags, "Invalid or duplicate discriminator")
                require(self.records[name].get("base") == union["name"] and "valid" in self.records[name], "Variant base/validator mismatch")
                variants.add(name)
                tags.add(tag)
        require(all("base" not in record or record["name"] in variants for record in self.records.values()), "Unregistered derived record")
        for rule in self.rules.values():
            keys(rule, {"name", "parameters", "valid"})
            self.named(rule["parameters"])
            for field in rule["parameters"]:
                keys(field, {"name", "type", "nullable"})
                require(type(field["nullable"]) is bool, "nullable must be boolean")
                self.type_name(field, "cs")
        if self.full:
            require(all(name in self.constants and self.constants[name]["type"] == "i32" and
                        self.constants[name]["value"] == value for name, value in
                        zip(("Revision", "FrontendContract"), profiles[schema["profile"]])),
                    "Transport profile identity mismatch")
            reached = set()
            def reach(name):
                if name in reached: return
                reached.add(name)
                if name in self.unions:
                    for variant in self.unions[name]["variants"]: reach(variant["type"])
                elif name in self.records:
                    for field in self.records[name]["fields"]:
                        target = field["type"].removesuffix("[]")
                        if target in self.records or target in self.unions: reach(target)
            for name in schema["roots"]:
                require(name in self.records and "valid" in self.records[name], "Missing validated wire root")
                reach(name)
            require(set(self.records) | set(self.unions) == reached, "Unreachable declaration in complete root closure")

    @staticmethod
    def named(items: list[dict]) -> dict:
        require(isinstance(items, list), "Expected list of declarations")
        result = {}
        for item in items:
            require(isinstance(item, dict) and "name" in item, "Missing declaration name")
            name = identifier(item["name"])
            require(name not in result, f"Duplicate declaration: {name}")
            result[name] = item
        return result

    def fields(self, fields: list[dict]) -> dict:
        result = self.named(fields)
        optional_seen = False
        for field in fields:
            keys(field, {"name", "type", "presence", "nullable"}, {"default", "elements_nullable"})
            require(type(field["nullable"]) is bool, "nullable must be boolean")
            require(field["presence"] in {"required", "optional"}, "Invalid presence")
            optional = field["presence"] == "optional"
            require(not optional_seen or optional, "Required constructor argument follows optional")
            optional_seen |= optional
            require(optional == ("default" in field), "Only optional fields require explicit defaults")
            if optional:
                if isinstance(field["default"], dict):
                    keys(field["default"], {"constant"})
                    name = identifier(field["default"]["constant"])
                    require(not field["nullable"] and field["type"] == "string" and name in self.constants and self.constants[name]["type"] == "string", "Default constant must match nonnullable string")
                else:
                    require((field["nullable"] and field["default"] is None) or
                        (not field["nullable"] and field["type"] == "bool" and field["default"] is False) or
                        (not field["nullable"] and field["type"] == "guid" and field["default"] == "00000000-0000-0000-0000-000000000000") or
                        (not field["nullable"] and field["type"] == "string" and field["default"] == "") or
                        (not field["nullable"] and type(field["default"]) is int and field["default"] == 0 and
                         (field["type"] in {"i32", "i64"} or field["type"] in self.enums and 0 in self.enums[field["type"]]["values"].values())),
                        "Unsupported explicit default")
            self.type_name(field, "cs")
        return result

    def type_name(self, field: dict, language: str) -> str:
        name = field["type"]
        require(isinstance(name, str), "Type must be a string")
        array = name.endswith("[]")
        element = name[:-2] if array else name
        require(element in PRIMITIVES or element in self.enums or element in self.records or element in self.unions,
                f"Unresolved type: {element}")
        value = PRIMITIVES[element][0 if language == "cs" else 1] if element in PRIMITIVES else element
        if "elements_nullable" in field:
            require(array and type(field["elements_nullable"]) is bool, "elements_nullable requires array and boolean")
            if field["elements_nullable"]:
                value = value + "?" if language == "cs" else f"Option<{value}>"
        if array:
            value = value + "[]" if language == "cs" else f"Vec<{value}>"
        if field["nullable"]:
            value = value + "?" if language == "cs" else f"Option<{value}>"
        return value

    def field(self, name: str, fields: dict, language: str, owner: str) -> tuple[dict, str]:
        require(isinstance(name, str), "Constraint field path must be a string")
        if "." in name:
            parts = name.split(".")
            field, value = self.field(parts[0], fields, language, owner)
            for part in parts[1:]:
                require(field["type"] in self.records and not field["nullable"],
                        "Dotted paths require nonnullable records; use within for nullable records")
                field, value = self.field(part, self.scope(self.records[field["type"]]), language, value + ".")
            return field, value
        name = identifier(name)
        require(name in fields, f"Unknown constraint field: {name}")
        field = fields[name]
        value = owner + (name if language == "cs" else snake(name))
        return field, value

    def scope(self, record: dict) -> dict:
        fields = self.named(record["fields"])
        fields.update({item["name"]: {"name": item["name"], "type": "@check", "nullable": False}
                       for item in record.get("computed", [])})
        return fields

    def rule_type_name(self, field: dict, language: str) -> str:
        if language == "rs" and field["type"] in self.records:
            view = "&" + field["type"]
            return "Option<" + view + ">" if field["nullable"] else view
        if language == "rs" and field["type"] == "string":
            return "Option<&str>" if field["nullable"] else "&str"
        if language == "rs" and field["type"].endswith("[]"):
            element = dict(field, type=field["type"][:-2], nullable=False)
            view = "&[" + self.type_name(element, "rs") + "]"
            return "Option<" + view + ">" if field["nullable"] else view
        return self.type_name(field, language)

    def scalar(self, field: dict, value: str, language: str) -> str:
        return value + ".0" if language == "rs" and field["type"] in self.enums else value

    def predicate(self, field: dict, value: str, language: str, emit) -> str:
        if field["nullable"]:
            if language == "rs":
                body = emit(self.scalar(field, 'item', language))
                # Numeric predicate emitters wrap the whole comparison.
                if body.startswith("(") and body.endswith(")"):
                    body = body[1:-1]
                return f"{value}.is_some_and(|item| {body})"
            return f"({value}.HasValue && {emit(value + '.Value')})"
        return emit(self.scalar(field, value, language))

    def expression(self, expr, fields: dict, language: str, owner: str) -> str:
        if type(expr) is bool:
            return literal(expr, language)
        require(isinstance(expr, dict) and len(expr) == 1, "Expected one constraint operator")
        op, arg = next(iter(expr.items()))
        recurse = lambda value: self.expression(value, fields, language, owner)
        if op in {"all", "any"}:
            require(isinstance(arg, list) and len(arg) > 0, "Empty boolean constraint")
            return "(" + (" && " if op == "all" else " || ").join(recurse(v) for v in arg) + ")"
        if op == "if":
            require(isinstance(arg, list) and len(arg) == 3, "if needs three operands")
            condition, yes, no = map(recurse, arg)
            if language == "rs":
                yes = self.rust_body(arg[1], fields, owner)
                no = self.rust_body(arg[2], fields, owner)
            return f"({condition} ? {yes} : {no})" if language == "cs" else f"(if {condition} {{ {yes} }} else {{ {no} }})"
        if op == "not":
            return f"(!{recurse(arg)})"
        if op == "check":
            field, value = self.field(arg, fields, language, owner)
            require(field["type"] == "@check", "check requires a declared computed predicate")
            return value if language == "cs" else value + "()"
        if op == "variant_is":
            keys(arg, {"field", "variant"})
            field, value = self.field(arg["field"], fields, language, owner)
            require(field["type"] in self.unions, "variant_is requires a declared union")
            variant = identifier(arg["variant"])
            require(any(item["type"] == variant for item in self.unions[field["type"]]["variants"]),
                    "variant_is requires a member of that closed union")
            if language == "cs":
                return f"({value} is {variant})"
            pattern = f"{field['type']}::{variant}(_)"
            if field["nullable"]:
                return f"matches!({value}.as_ref(), Some({pattern}))"
            return f"matches!(&{value}, {pattern})"
        if op in {"no_nul", "valid_unicode"}:
            field, value = self.field(arg, fields, language, owner)
            require(field["type"] == "string", "Text validation requires a string field")
            if language == "cs":
                return (f"({value} is not null && !{value}.Contains('\\0'))" if op == "no_nul"
                        else f"PanelContractRules.ValidUnicode({value})")
            if op == "valid_unicode":
                return f"{value}.is_some()" if field["nullable"] else "true"
            return (f"{value}.as_deref().is_some_and(|text| !text.contains('\\0'))" if field["nullable"]
                    else f"(!{value}.contains('\\0'))")
        if op == "within":
            keys(arg, {"field", "valid"})
            field, value = self.field(arg["field"], fields, language, owner)
            require(field["type"] in self.records, "within requires a record field")
            nested = self.named(self.records[field["type"]]["fields"])
            if language == "cs":
                return f"({value} is not null && {self.expression(arg['valid'], nested, language, value + '.')})"
            if field["nullable"]:
                return f"{value}.as_ref().is_some_and(|item| {self.rust_body(arg['valid'], nested, 'item.')})"
            return self.expression(arg["valid"], nested, language, value + ".")
        if op == "eq_fields":
            require(isinstance(arg, list) and len(arg) == 2, "eq_fields needs two fields")
            left, lhs = self.field(arg[0], fields, language, owner)
            right, rhs = self.field(arg[1], fields, language, owner)
            require(left["type"] == right["type"] and left["nullable"] == right["nullable"] and
                    (left["type"] in {"i32", "i64", "u8", "u32", "u64", "bool"} or left["type"] in self.enums), "eq_fields requires matching scalar types")
            return f"({lhs} == {rhs})"
        if op == "eq_constant":
            keys(arg, {"field", "constant"})
            field, value = self.field(arg["field"], fields, language, owner)
            name = identifier(arg["constant"])
            require(field["type"] == "i32" and name in self.constants and self.constants[name]["type"] == "i32", "eq_constant needs i32 field and source")
            code = "PanelProtocol." + name if language == "cs" else snake(name).upper()
            return self.predicate(field, value, language, lambda x: f"({x} == {code})")
        if op == "equivalent":
            require(isinstance(arg, list) and len(arg) == 2, "equivalent requires two predicates")
            return f"({recurse(arg[0])} == {recurse(arg[1])})"
        if op == "cases":
            keys(arg, {"field", "arms", "default"})
            field, value = self.field(arg["field"], fields, language, owner)
            require(field["type"] in self.enums and not field["nullable"], "cases requires nonnullable enum")
            require(isinstance(arg["arms"], list) and arg["arms"] and arg["default"] is False, "Closed cases need arms and false fallback")
            mapping = {v: k for k, v in self.enums[field["type"]]["values"].items()}
            seen, arms = set(), []
            for arm in arg["arms"]:
                keys(arm, {"values", "valid"})
                values = arm["values"]
                require(isinstance(values, list) and values and all(type(v) is int and v in mapping for v in values), "Invalid case values")
                require(len(set(values)) == len(values) and not seen.intersection(values), "Overlapping case arms")
                seen.update(values)
                if language == "cs":
                    pattern = " or ".join(field["type"] + "." + mapping[v] for v in values)
                    arms.append(pattern + " => " + recurse(arm["valid"]))
                else:
                    arms.append(" | ".join(map(str, values)) + " => " + self.rust_body(arm["valid"], fields, owner))
            if language == "cs":
                return "(" + value + " switch { " + ", ".join(arms) + ", _ => false })"
            return "(match " + value + ".0 { " + ", ".join(arms) + ", _ => false })"
        if op == "rule":
            keys(arg, {"name", "arguments"})
            rule_name = identifier(arg["name"])
            require(rule_name in self.rules and isinstance(arg["arguments"], dict), "Unknown rule reference")
            rule = self.rules[rule_name]
            require(set(arg["arguments"]) == {p["name"] for p in rule["parameters"]}, "Rule argument mismatch")
            arguments = []
            for parameter in rule["parameters"]:
                field, value = self.field(arg["arguments"][parameter["name"]], fields, language, owner)
                require(field["type"] == parameter["type"] and
                        field.get("elements_nullable", False) == parameter.get("elements_nullable", False) and
                        (parameter["nullable"] or not field["nullable"]), "Rule argument type/nullability mismatch")
                if language == "rs":
                    if field["type"].endswith("[]"):
                        value = value + (".as_deref()" if field["nullable"] else ".as_slice()")
                        if parameter["nullable"] and not field["nullable"]: value = "Some(" + value + ")"
                    elif field["type"] == "string":
                        if field["nullable"]:
                            value += ".as_deref()"
                        elif owner:
                            value += ".as_str()"
                        if parameter["nullable"] and not field["nullable"]: value = "Some(" + value + ")"
                    elif field["type"] in self.records:
                        if field["nullable"]:
                            value += ".as_ref()"
                        else:
                            value = "&" + value
                            if parameter["nullable"]: value = "Some(" + value + ")"
                    else:
                        require(field["type"] in {"i32", "i64", "u8", "u32", "f64", "bool"} or field["type"] in self.enums,
                                "Rule calls on non-array owned references are not implemented yet")
                        if parameter["nullable"] and not field["nullable"]: value = "Some(" + value + ")"
                arguments.append(value)
            name = "PanelContractRules." + rule["name"] if language == "cs" else snake(rule["name"])
            return name + "(" + ", ".join(arguments) + ")"
        if op in {"truthy", "guid_nonempty", "valid"}:
            field, value = self.field(arg, fields, language, owner)
            if op == "truthy":
                require(field["type"] == "bool", "truthy requires bool")
                return self.predicate(field, value, language, lambda x: x)
            if op == "guid_nonempty":
                require(field["type"] == "guid", "guid_nonempty requires Guid")
                if field["nullable"]:
                    return f"({value}.HasValue && {value}.Value != Guid.Empty)" if language == "cs" else f"{value}.as_ref().is_some_and(|item| !item.empty())"
                return f"({value} != Guid.Empty)" if language == "cs" else f"!{value}.empty()"
            name = field["type"]
            require(name in self.unions or name in self.records and ("valid" in self.records[name] or "base" in self.records[name]), "valid requires validated record")
            if language == "cs":
                return f"({value} is {{ Valid: true }})"
            return f"{value}.as_ref().is_some_and(|item| item.valid())" if field["nullable"] else f"{value}.valid()"
        if op == "absent":
            field, value = self.field(arg, fields, language, owner)
            require(field["nullable"], "absent requires nullable field")
            return f"({value} is null)" if language == "cs" else f"{value}.is_none()"
        if op == "defined":
            field, value = self.field(arg, fields, language, owner)
            require(field["type"] in self.enums, "defined requires enum")
            if field["nullable"]:
                return f"({value}.HasValue && Enum.IsDefined({value}.Value))" if language == "cs" else f"{value}.is_some_and(|item| item.is_defined())"
            return f"Enum.IsDefined({value})" if language == "cs" else f"{value}.is_defined()"
        if op in {"eq", "gt", "gte"}:
            require(isinstance(arg, list) and len(arg) == 2, "Comparison needs two operands")
            keys(arg[0], {"field"})
            require(type(arg[1]) is int, "This slice compares integer literals only")
            field, value = self.field(arg[0]["field"], fields, language, owner)
            require(field["type"] in {"i32", "i64", "u8", "u32"}, "Comparison requires integer field")
            operator = {"eq": "==", "gt": ">", "gte": ">="}[op]
            return self.predicate(field, value, language, lambda x: f"({x} {operator} {arg[1]})")
        if op in {"in", "range"}:
            keys(arg, {"field", "values"} if op == "in" else {"field", "minimum", "maximum"})
            field, value = self.field(arg["field"], fields, language, owner)
            require(field["type"] in {"i32", "i64", "u8", "u32", "f64"} or field["type"] in self.enums, "Numeric membership required")
            if op == "range":
                def bound(raw):
                    if isinstance(raw, dict):
                        keys(raw, {"constant"})
                        name = raw["constant"]
                        require(name in self.constants, "Unknown bound constant")
                        constant = self.constants[name]
                        require(constant["type"] == "i32" and type(constant["value"]) is int, "Bound constant must be integer")
                        code = "PanelProtocol." + name if language == "cs" else snake(name).upper()
                        if language == "rs" and field["type"] != "i32":
                            code = f"({code} as {field['type']})"
                        return constant["value"], code
                    return raw, literal(raw, language)
                low, low_code = bound(arg["minimum"])
                high, high_code = bound(arg["maximum"])
                number_types = {int, float} if field["type"] == "f64" else {int}
                require(type(low) in number_types and type(high) in number_types and
                        (type(low) is int or math.isfinite(low)) and (type(high) is int or math.isfinite(high)) and low <= high, "Invalid range")
                if field["type"] == "f64" and language == "rs":
                    if not isinstance(arg["minimum"], dict): low_code = repr(float(low))
                    if not isinstance(arg["maximum"], dict): high_code = repr(float(high))
                if field["type"] in {"u8", "u32"} and low == 0:
                    return self.predicate(field, value, language, lambda x: f"({x} <= {high_code})")
                return self.predicate(field, value, language, lambda x: f"({x} >= {low_code} && {x} <= {high_code})")
            require(field["type"] != "f64", "Float membership is not implemented")
            values = arg["values"]
            require(isinstance(values, list) and values and all(type(v) is int for v in values), "Invalid set")
            def membership(x):
                if language == "rs":
                    return f"matches!({x}, " + " | ".join(map(str, values)) + ")"
                if field["type"] in self.enums:
                    mapping = {v: k for k, v in self.enums[field["type"]]["values"].items()}
                    require(all(v in mapping for v in values), "Undeclared enum value in constraint")
                    return f"({x} is " + " or ".join(field["type"] + "." + mapping[v] for v in values) + ")"
                return f"({x} is " + " or ".join(map(str, values)) + ")"
            return self.predicate(field, value, language, membership)
        if op in {"count", "each"}:
            if op == "count":
                keys(arg, {"field"}, {"exact", "maximum"})
                require(("exact" in arg) != ("maximum" in arg), "count needs exactly one bound")
            else:
                keys(arg, {"field", "valid"})
            field, value = self.field(arg["field"], fields, language, owner)
            require(field["type"].endswith("[]"), "Expected array")
            if op == "count":
                bound = arg.get("exact", arg.get("maximum"))
                require(type(bound) is int and bound >= 0, "Invalid array count")
                cs_bound = str(bound) if "exact" in arg else f"<= {bound}"
                rs_operator = "==" if "exact" in arg else "<="
                if language == "cs":
                    return f"({value} is {{ Length: {cs_bound} }})"
                if field["nullable"]:
                    return f"{value}.as_ref().is_some_and(|items| items.len() {rs_operator} {bound})"
                return f"({value}.len() {rs_operator} {bound})"
            element = field["type"][:-2]
            require(element in self.records, "each needs record elements")
            require(not field.get("elements_nullable", False), "Nullable record each not implemented yet")
            item_fields = self.named(self.records[element]["fields"])
            condition = self.expression(arg["valid"], item_fields, language, "item.") if language == "cs" else self.rust_body(arg["valid"], item_fields, "item.")
            if language == "cs":
                return f"({value} is not null && {value}.All(item => item is not null && {condition}))"
            sequence = "items" if field["nullable"] else value
            iteration = f"{sequence}.iter().all(|item| {condition})"
            return f"{value}.as_ref().is_some_and(|items| {iteration})" if field["nullable"] else iteration
        if op == "each_valid":
            field, value = self.field(arg, fields, language, owner)
            element = field["type"].removesuffix("[]")
            require(field["type"].endswith("[]") and not field.get("elements_nullable", False) and
                    (element in self.unions or element in self.records and ("valid" in self.records[element] or "base" in self.records[element])), "each_valid requires nonnullable validated record elements")
            if language == "cs":
                return f"({value} is not null && {value}.All(item => item is {{ Valid: true }}))"
            sequence = "items" if field["nullable"] else value
            condition = f"{sequence}.iter().all(|item| item.valid())"
            return f"{value}.as_ref().is_some_and(|items| {condition})" if field["nullable"] else condition
        if op == "each_rule":
            keys(arg, {"field", "rule"})
            field, value = self.field(arg["field"], fields, language, owner)
            rule_name = identifier(arg["rule"])
            require(field["type"] == "string[]" and rule_name in self.rules, "each_rule needs string array and rule")
            parameters = self.rules[rule_name]["parameters"]
            require(len(parameters) == 1 and parameters[0]["type"] == "string", "each_rule requires unary string rule")
            require(parameters[0]["nullable"] or not field.get("elements_nullable", False), "each_rule element nullability mismatch")
            if language == "cs":
                return f"({value} is not null && {value}.All(item => PanelContractRules.{rule_name}(item)))"
            sequence = "items" if field["nullable"] else value
            item = "item.as_deref()" if field.get("elements_nullable", False) else "item.as_str()"
            if parameters[0]["nullable"] and not field.get("elements_nullable", False): item = f"Some({item})"
            iteration = f"{sequence}.iter().all(|item| {snake(rule_name)}({item}))"
            return f"{value}.as_ref().is_some_and(|items| {iteration})" if field["nullable"] else iteration
        if op == "csv":
            keys(arg, {"field", "constant"})
            field, value = self.field(arg["field"], fields, language, owner)
            constant = identifier(arg["constant"])
            require(field["type"] == "string" and constant in self.constants and self.constants[constant]["type"] == "string[]", "csv requires string and string-array constant")
            if language == "cs":
                ids = "ids" + field["name"]
                return f"({value} is not null && ({value}.Length == 0 || {value}.Split(',') is var {ids} && {ids}.All(id => PanelProtocol.{constant}.Contains(id, StringComparer.Ordinal)) && {ids}.Distinct(StringComparer.Ordinal).Count() == {ids}.Length))"
            text = "text" if field["nullable"] else value + ".as_str()" if owner else value
            body = f"{text}.is_empty() || {{ let ids: Vec<_> = {text}.split(',').collect(); ids.iter().all(|id| {snake(constant).upper()}.contains(id)) && ids.iter().collect::<std::collections::HashSet<_>>().len() == ids.len() }}"
            if field["nullable"]: return f"{value}.as_deref().is_some_and(|text| {body})"
            return f"({body})"
        if op == "each_string":
            keys(arg, {"field", "values"})
            field, value = self.field(arg["field"], fields, language, owner)
            require(field["type"] == "string[]", "each_string requires string array")
            values = arg["values"]
            require(isinstance(values, list) and values and all(v is None or isinstance(v, str) for v in values), "Invalid string set")
            require(len(set(values)) == len(values), "Duplicate string constraint value")
            nullable = field.get("elements_nullable", False)
            require(nullable or None not in values, "Null member requires nullable elements")
            if language == "cs":
                pattern = " or ".join(literal(v, "cs") for v in values)
                return f"({value} is not null && {value}.All(item => item is {pattern}))"
            patterns = " | ".join((f"Some({literal(v, 'rs')})" if nullable else literal(v, "rs")) if v is not None else "None" for v in values)
            item = "item.as_deref()" if nullable else "item.as_str()"
            sequence = "items" if field["nullable"] else value
            iteration = f"{sequence}.iter().all(|item| matches!({item}, {patterns}))"
            return f"{value}.as_ref().is_some_and(|items| {iteration})" if field["nullable"] else iteration
        if op in {"unique_non_null", "unique_including_null"}:
            projection = None
            if isinstance(arg, dict):
                keys(arg, {"field", "key"})
                field, value = self.field(arg["field"], fields, language, owner)
                require(field["type"].endswith("[]") and field["type"][:-2] in self.records, "Unique projection requires record array")
                require(not field.get("elements_nullable", False), "Nullable record projection not implemented")
                record_fields = self.named(self.records[field["type"][:-2]]["fields"])
                key, projection = self.field(arg["key"], record_fields, language, "item.")
                require(key["type"] == "string", "Unique key must be string")
            else:
                field, value = self.field(arg, fields, language, owner)
                require(field["type"] == "string[]", "String uniqueness requires string array")
            non_null = op == "unique_non_null"
            if language == "cs":
                sequence = f"{value}.Select(item => {projection})" if projection else value
                count = f"{sequence}.Count(item => item != null)" if non_null else f"{value}.Length"
                if non_null: sequence += ".OfType<string>()"
                return f"({value} is not null && {sequence}.Distinct(StringComparer.Ordinal).Count() == {count})"
            target = "items" if field["nullable"] else value
            sequence = f"{target}.iter()"
            if projection: sequence += f".map(|item| &{projection})"
            if non_null and (key["nullable"] if projection else field.get("elements_nullable", False)): sequence += ".flatten()"
            condition = f"{sequence}.collect::<std::collections::HashSet<_>>().len() == {sequence}.count()"
            return f"{value}.as_ref().is_some_and(|items| {condition})" if field["nullable"] else condition
        if op in {"string_in", "forbidden_characters", "ascii_ends_with_ignore_case"}:
            keys(arg, {"field", "characters"} if op == "forbidden_characters" else {"field", "values"})
            field, value = self.field(arg["field"], fields, language, owner)
            require(field["type"] == "string" and (op == "string_in" or not field["nullable"]), "String operation requires compatible string")
            if op == "forbidden_characters":
                characters = arg["characters"]
                require(isinstance(characters, str) and characters and all(32 <= ord(c) < 127 for c in characters), "Invalid forbidden ASCII characters")
                if language == "cs":
                    return f"({value} is not null && {value}.All(character => !{literal(characters, 'cs')}.Contains(character)))"
                return f"{value}.bytes().all(|byte| !b{literal(characters, 'rs')}.contains(&byte))"
            values = arg["values"]
            require(isinstance(values, list) and values and all(isinstance(v, str) and (op == "string_in" or v) for v in values) and len(set(values)) == len(values), "Invalid string values")
            if op == "string_in":
                if language == "cs":
                    return f"({value} is " + " or ".join(literal(v, "cs") for v in values) + ")"
                if field["nullable"]:
                    text = value + ".as_deref()"
                    patterns = " | ".join("Some(" + literal(v, "rs") + ")" for v in values)
                else:
                    text = value + ".as_str()" if owner else value
                    patterns = " | ".join(literal(v, "rs") for v in values)
                return f"matches!({text}, {patterns})"
            require(all(v.isascii() for v in values), "Suffix comparison supports ASCII suffixes only")
            if language == "cs":
                return f"({value} is not null && (" + " || ".join(f"{value}.EndsWith({literal(v, 'cs')}, StringComparison.OrdinalIgnoreCase)" for v in values) + "))"
            return "(" + " || ".join(f"{value}.get({value}.len().saturating_sub({literal(v, 'rs')}.len())..).is_some_and(|suffix| suffix.eq_ignore_ascii_case({literal(v, 'rs')}))" for v in values) + ")"
        if op in {"utf16_length", "ascii_chars", "first_ascii_alnum", "no_controls"}:
            if op in {"utf16_length", "ascii_chars"}:
                keys(arg, {"field", "minimum", "maximum"} if op == "utf16_length" else {"field", "characters"})
                name = arg["field"]
            else:
                name = arg
            field, value = self.field(name, fields, language, owner)
            require(field["type"] == "string", "String constraint requires string field")
            text = "text" if field["nullable"] else value
            if op == "utf16_length":
                low, high = arg["minimum"], arg["maximum"]
                require(type(low) is int and type(high) is int and 0 <= low <= high, "Invalid UTF-16 bound")
                cs_condition = f"{value} is {{ Length: >= {low} and <= {high} }}"
                rs_condition = f"({low}..={high}).contains(&{text}.encode_utf16().count())"
            elif op == "ascii_chars":
                chars = arg["characters"]
                require(isinstance(chars, str) and chars and all(32 <= ord(c) < 127 for c in chars), "Expected printable ASCII alphabet")
                cs_condition = f"{value} is not null && {value}.All(character => {literal(chars, 'cs')}.Contains(character))"
                rs_condition = f"{text}.bytes().all(|byte| b{literal(chars, 'rs')}.contains(&byte))"
            elif op == "first_ascii_alnum":
                cs_condition = f"{value} is {{ Length: > 0 }} && char.IsAsciiLetterOrDigit({value}[0])"
                rs_condition = f"{text}.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)"
            else:
                cs_condition = f"{value} is not null && !{value}.Any(char.IsControl)"
                rs_condition = f"!{text}.chars().any(char::is_control)"
            if language == "cs":
                return f"({cs_condition})"
            if field["nullable"]:
                return f"{value}.as_ref().is_some_and(|text| {rs_condition})"
            return rs_condition
        raise ValueError(f"Unsupported constraint operator: {op}")

    def rust_body(self, expr, fields: dict, owner: str) -> str:
        value = self.expression(expr, fields, "rs", owner)
        # These emitters wrap their entire expression. Remove only the outer
        # pair in a function/block body, retaining inner precedence unchanged.
        if isinstance(expr, dict) and next(iter(expr)) in {"all", "any", "if", "eq", "gt", "gte", "range", "count", "in", "equivalent", "cases", "eq_constant", "csv", "eq_fields", "within", "not"}:
            if value.startswith("(") and value.endswith(")"):
                return value[1:-1]
        return value

    def generate(self, schema_digest: str, generator_digest: str) -> dict[str, bytes]:
        header = ["// Generated transport declarations; DO NOT EDIT.",
                  "// Structurally closed wire roots; product pairing is verified separately." if self.full else
                  "// Mechanism slice only; not connected to a product build.",
                  f"// Schema SHA256: {schema_digest}", f"// Generator SHA256: {generator_digest}"]
        cs = header + ["#nullable enable", "using System;", "using System.Linq;", "using System.Text.Json.Serialization;", "",
                       f"namespace {self.schema['namespace']};", "", "public static partial class PanelProtocol", "{"]
        required_nullable = any(field["nullable"] and field["presence"] == "required"
                                for record in self.records.values() for field in record["fields"])
        rs = header + ["use serde::{Deserialize, Deserializer, Serialize};" if required_nullable else "use serde::{Deserialize, Serialize};", ""]
        if required_nullable:
            rs += ["fn required_option<'de, D: Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<Option<T>, D::Error> {",
                   "    Option::<T>::deserialize(d)", "}", ""]
        if any(field["type"].removesuffix("[]") == "guid" for record in self.records.values() for field in record["fields"]):
            # Preserve the existing protocol/models.rs Guid reader: D format,
            # ASCII hex, lowercase canonical form and the same empty identity.
            rs += '''#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct TransportGuid(String);
impl Default for TransportGuid {
    fn default() -> Self { Self("00000000-0000-0000-0000-000000000000".into()) }
}
impl TryFrom<String> for TransportGuid {
    type Error = &'static str;
    fn try_from(value: String) -> Result<Self, Self::Error> {
        if value.len() != 36 || !value.bytes().enumerate().all(|(index, byte)| {
            if [8, 13, 18, 23].contains(&index) { byte == b'-' } else { byte.is_ascii_hexdigit() }
        }) { return Err("Invalid GUID"); }
        Ok(Self(value.to_ascii_lowercase()))
    }
}
impl From<TransportGuid> for String {
    fn from(value: TransportGuid) -> Self { value.0 }
}
impl TransportGuid {
    pub fn empty(&self) -> bool { self == &Self::default() }
}
'''.splitlines() + [""]
        constants = self.named(self.schema["constants"])
        for constant in constants.values():
            value = constant["value"]
            if constant["type"] == "string[]":
                cs.append(f"    public static readonly string[] {constant['name']} = [" + ", ".join(literal(v, "cs") for v in value) + "];")
                rs.append(f"pub const {snake(constant['name']).upper()}: &[&str] = &[" + ", ".join(literal(v, "rs") for v in value) + "];")
            else:
                cs.append(f"    public const {PRIMITIVES[constant['type']][0]} {constant['name']} = {literal(value, 'cs')};")
                rust_type = "i32" if constant["type"] == "i32" else "&str"
                rs.append(f"pub const {snake(constant['name']).upper()}: {rust_type} = {literal(value, 'rs')};")
        cs += [f'    public const string Profile = "{self.schema["profile"]}";',
               f'    public const string TransportSchemaDigest = "{schema_digest}";',
               f'    public const string TransportGeneratorDigest = "{generator_digest}";', "}", ""]
        rs += [f'pub const TRANSPORT_PROFILE: &str = "{self.schema["profile"]}";',
               f'pub const TRANSPORT_SCHEMA_DIGEST: &str = "{schema_digest}";',
               f'pub const TRANSPORT_GENERATOR_DIGEST: &str = "{generator_digest}";', ""]
        for enum in self.enums.values():
            name, values = enum["name"], enum["values"]
            cs += [f"public enum {name} {{ " + ", ".join(f"{k} = {v}" for k, v in values.items()) + " }", ""]
            # Transparent numeric wrappers retain unknown i32 values for the existing Valid stage.
            rs += ["#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]", "#[serde(transparent)]",
                   f"pub struct {name}(pub i32);", f"impl {name} {{",
                   "    pub fn is_defined(self) -> bool { matches!(self.0, " + " | ".join(map(str, values.values())) + ") }", "}", ""]
        for union in self.unions.values():
            name = union["name"]
            cs += [f"[JsonPolymorphic(TypeDiscriminatorPropertyName = {literal(union['discriminator'], 'cs')})]"]
            cs += [f"[JsonDerivedType(typeof({variant['type']}), {literal(variant['tag'], 'cs')})]" for variant in union["variants"]]
            cs += [f"public abstract partial record {name}", "{", "    [JsonIgnore] public bool Valid => this switch", "    {"]
            for variant in union["variants"]:
                record = self.records[variant["type"]]
                condition = self.expression(record["valid"], self.named(record["fields"]), "cs", "value.")
                cs.append(f"        {record['name']} value => {condition},")
            cs += ["        _ => false", "    };", "}", ""]
            rs += ["#[derive(Clone, Debug, Serialize, Deserialize)]",
                   f"#[serde(tag = {literal(union['discriminator'], 'rs')}, deny_unknown_fields)]", f"pub enum {name} {{"]
            for variant in union["variants"]:
                rs += [f"    #[serde(rename = {literal(variant['tag'], 'rs')})]", f"    {variant['type']}({variant['type']}),"]
            rs += ["}", f"impl {name} {{", "    pub fn valid(&self) -> bool {", "        match self {"]
            rs += [f"            Self::{variant['type']}(value) => value.valid()," for variant in union["variants"]]
            rs += ["        }", "    }", "}", ""]
        cs += ["public static class PanelContractRules", "{"]
        # This helper validates UTF-16 strings received from JSON; Rust strings
        # already consist of valid Unicode scalar values. It is transport-only.
        if '"valid_unicode"' in json.dumps(self.schema):
            require("ValidUnicode" not in self.rules, "Reserved generated text helper")
            cs += ["    public static bool ValidUnicode(string? value)", "    {",
                   "        if (value is null) return false;",
                   "        for (int i = 0; i < value.Length; i++)",
                   "        {",
                   "            if (char.IsHighSurrogate(value[i]))",
                   "            {",
                   "                if (++i >= value.Length || !char.IsLowSurrogate(value[i])) return false;",
                   "            }",
                   "            else if (char.IsLowSurrogate(value[i])) return false;",
                   "        }", "        return true;", "    }"]
        for rule in self.rules.values():
            fields = self.named(rule["parameters"])
            cs_params = ", ".join(self.type_name(f, "cs") + " " + f["name"] for f in fields.values())
            rs_params = ", ".join(snake(f["name"]) + ": " + self.rule_type_name(f, "rs") for f in fields.values())
            cs.append(f"    public static bool {rule['name']}({cs_params}) => {self.expression(rule['valid'], fields, 'cs', '')};")
            rs += [f"pub fn {snake(rule['name'])}({rs_params}) -> bool {{", f"    {self.rust_body(rule['valid'], fields, '')}", "}", ""]
        cs += ["}", ""]
        for record in self.records.values():
            name, fields = record["name"], self.fields(record["fields"])
            scope = self.scope(record)
            parameters = []
            for field in fields.values():
                parameter = self.type_name(field, "cs") + " " + field["name"]
                if "default" in field:
                    if isinstance(field["default"], dict):
                        default = "PanelProtocol." + field["default"]["constant"]
                    elif field["type"] in self.enums and not field["nullable"]:
                        member = next(k for k, v in self.enums[field["type"]]["values"].items() if v == field["default"])
                        default = field["type"] + "." + member
                    else:
                        default = "default" if field["type"] == "guid" and not field["nullable"] else literal(field["default"], "cs")
                    parameter += " = " + default
                parameters.append(parameter)
            declaration = f"public sealed partial record {name}" + ("(" + ", ".join(parameters) + ")" if parameters else "")
            if "base" in record:
                declaration += " : " + record["base"]
            cs_members, rs_members = [], []
            if "valid" in record:
                if "base" not in record:
                    cs_members.append(f"    [JsonIgnore] public bool Valid => {self.expression(record['valid'], scope, 'cs', '')};")
                rs_members.append(f"    pub fn valid(&self) -> bool {{ {self.rust_body(record['valid'], scope, 'self.')} }}")
            for computed in record.get("computed", []):
                access = computed.get("access", "public")
                cs_prefix = "[JsonIgnore] public" if access == "public" else "private"
                rs_prefix = "pub " if access == "public" else ""
                cs_members.append(f"    {cs_prefix} bool {computed['name']} => {self.expression(computed['value'], scope, 'cs', '')};")
                rs_members.append(f"    {rs_prefix}fn {snake(computed['name'])}(&self) -> bool {{ {self.rust_body(computed['value'], scope, 'self.')} }}")
            for constant in record.get("constants", []):
                typ = constant["type"]
                cs_type, rs_type = {"i32": ("int", "i32"), "string": ("string", "&'static str"), "string[]": ("string[]", "&'static [&'static str]")}[typ]
                modifier = "static readonly" if typ == "string[]" else "const"
                cs_members.append(f"    public {modifier} {cs_type} {constant['name']} = PanelProtocol.{constant['constant']};")
                rs_members.append(f"    pub const {snake(constant['name']).upper()}: {rs_type} = {snake(constant['constant']).upper()};")
            for method in record.get("methods", []):
                parameters = self.rules[method["rule"]]["parameters"]
                aliases = method["parameter_names"]
                cs_params = ", ".join(self.type_name(p, "cs") + " @" + aliases[p["name"]] for p in parameters)
                rs_params = ", ".join(aliases[p["name"]] + ": " + self.rule_type_name(p, "rs") for p in parameters)
                cs_args = ", ".join("@" + aliases[p["name"]] for p in parameters)
                rs_args = ", ".join(aliases[p["name"]] for p in parameters)
                cs_members.append(f"    public static bool {method['name']}({cs_params}) => PanelContractRules.{method['rule']}({cs_args});")
                rs_members.append(f"    pub fn {snake(method['name'])}({rs_params}) -> bool {{ {snake(method['rule'])}({rs_args}) }}")
            cs += [declaration, "{"] + cs_members + ["}", ""] if cs_members else [declaration + ";", ""]
            for field in fields.values():
                if isinstance(field.get("default"), dict):
                    default_fn = "default_" + snake(name) + "_" + snake(field["name"])
                    rs += [f"fn {default_fn}() -> String {{ {snake(field['default']['constant']).upper()}.to_owned() }}", ""]
            rs += ["#[derive(Clone, Debug, Serialize, Deserialize)]", "#[serde(deny_unknown_fields)]", f"pub struct {name} {{"]
            for field in fields.values():
                attributes = [f'rename = "{field["name"]}"']
                if field["presence"] == "optional":
                    attributes.append('default = "default_' + snake(name) + "_" + snake(field["name"]) + '"' if isinstance(field["default"], dict) else "default")
                elif field["nullable"]:
                    attributes.append('deserialize_with = "required_option"')
                rs += ["    #[serde(" + ", ".join(attributes) + ")]",
                       f"    pub {snake(field['name'])}: {self.type_name(field, 'rs')},"]
            rs += ["}", ""]
            if rs_members:
                rs += [f"impl {name} {{"] + rs_members + ["}", ""]
        cs += ["// Only the two wire roots are explicitly registered in the closed transport profile.",
               "[JsonSourceGenerationOptions(GenerationMode = JsonSourceGenerationMode.Metadata)]"]
        roots = self.schema["roots"] if self.full else list(self.unions) + list(self.records)
        cs += [f"[JsonSerializable(typeof({name}))]" for name in roots]
        context_name = "PanelJsonContext" if self.full else "PanelMechanismJsonContext"
        cs += [f"internal partial class {context_name} : JsonSerializerContext {{ }}", ""]
        files = {"csharp/PanelDtos.g.cs" if self.full else "csharp/MechanismDtos.g.cs": ("\n".join(cs)).encode("utf-8"),
                 "rust/panel_models.rs" if self.full else "rust/mechanism_models.rs": ("\n".join(rs)).encode("utf-8")}
        if self.full:
            identity = header + ["using System.Reflection;", ""]
            identity += [f"[assembly: AssemblyMetadata({literal(key, 'cs')}, {literal(value, 'cs')})]" for key, value in {
                "TransportProfile": self.schema["profile"], "TransportSchemaSha256": schema_digest,
                "TransportGeneratorSha256": generator_digest, "DeviceProtocol": str(self.constants["Revision"]["value"]),
                "FrontendContract": str(self.constants["FrontendContract"]["value"])}.items()]
            files["csharp/TransportIdentity.g.cs"] = ("\n".join(identity) + "\n").encode("utf-8")
        return files


def within_project(path: Path) -> Path:
    resolved = path.resolve()
    require(resolved.is_relative_to(PROJECT), "All generator paths must stay in this project")
    return resolved


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--schema", type=Path, default=TRANSPORT / "v15_contract2.schema.json")
    parser.add_argument("--output", type=Path, default=TRANSPORT / "generated")
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--write", action="store_true")
    mode.add_argument("--check", action="store_true")
    args = parser.parse_args()
    schema_path, output = within_project(args.schema), within_project(args.output)
    raw = schema_path.read_bytes()
    require(not raw.startswith(b"\xef\xbb\xbf") and b"\r" not in raw and raw.endswith(b"\n"), "Schema must be no-BOM UTF-8 with LF and final newline")
    schema = json.loads(raw.decode("utf-8"), object_pairs_hook=unique_object, parse_constant=reject_constant)
    generator_digest = digest(Path(__file__).read_bytes())
    if schema["profile"] == "V15VisualBoundary1":
        from visual_boundary import generate as generate_visual
        # Pin the whole profile compiler, not only this entrypoint's old hash.
        compiler_names = ["generate.py", "visual_boundary.py", "visual_codec.cs.in", "visual_codec.rs.in", "generate_visual_math.py"]
        compiler = {name: digest((Path(__file__).parent / name).read_bytes()) for name in compiler_names}
        generator_digest = digest(json.dumps(compiler, sort_keys=True, separators=(",", ":")).encode())
        files = generate_visual(schema, digest(raw), generator_digest, Generator, snake)
    else:
        files = Generator(schema).generate(digest(raw), generator_digest)
    manifest = {"format_version": 1, "profile": schema["profile"], "coverage": schema["coverage"],
                "complete_transport": schema["complete_transport"], "product_linked": False, "schema_sha256": digest(raw),
                "generator_sha256": generator_digest,
                "files": [{"path": name, "bytes": len(data), "sha256": digest(data)} for name, data in files.items()]}
    files["generation-manifest.json"] = (json.dumps(manifest, indent=2, ensure_ascii=True) + "\n").encode("utf-8")
    if output.exists():
        auxiliary = {"csharp/VisualTimelineMath.g.cs"} if schema["profile"] == "V15VisualBoundary1" else set()
        extras = sorted(path.relative_to(output).as_posix() for path in output.rglob("*")
                        if path.is_file() and path.relative_to(output).as_posix() not in files and path.relative_to(output).as_posix() not in auxiliary)
        require(not extras, f"Unexpected generated files; inspect explicitly instead of deleting: {extras}")
    mismatches = []
    for name, data in files.items():
        path = within_project(output / name)
        if args.write:
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(data)
        elif not path.is_file() or path.read_bytes() != data:
            mismatches.append(name)
    print(json.dumps({"mode": "write" if args.write else "check", "coverage": schema["coverage"],
                      "complete_transport": schema["complete_transport"], "files": len(files), "mismatches": mismatches}))
    return 1 if mismatches else 0


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except (OSError, ValueError, KeyError, TypeError) as error:
        print(f"contract generation failed: {error}", file=sys.stderr)
        raise SystemExit(2)
