#!/usr/bin/env python3
"""Soroban contract ABI snapshot generator (Issue #990)."""
from __future__ import annotations
import argparse, json, re, sys
from pathlib import Path
from typing import Any

ROOT = Path(__file__).resolve().parent.parent
SNAPSHOT_DIR = Path("contracts/abi-snapshots")
SCHEMA = "stellpoker.contract-abi/v1"
SYMBOL_RE = re.compile(r'(?:Symbol::new\([^,]+,\s*"([^"]+)"\)|symbol_short!\("([^"]+)"\))')
# Attributes and doc/line comments may appear between a marker attribute
# (`#[contract]`, `#[contracttype]`, ...) and the item it annotates.
ATTR_GAP = r'(?:\s*(?:#\[[^\]]*\]|///[^\n]*|//[^\n]*))*\s*'

def normalize_type(ty: str) -> str:
    ty = re.sub(r"\s+", " ", ty.strip()).replace("( ", "(").replace(" )", ")")
    ty = re.sub(r"\s*,\s*", ", ", ty).replace(", >", ">").replace(",>", ">")
    return ty

def split_top_level(text: str, sep: str = ",") -> list[str]:
    parts=[]; depth=0; cur=[]; i=0
    while i < len(text):
        c=text[i]
        if c=='"':
            cur.append(c); i+=1
            while i < len(text) and text[i]!='"':
                if text[i]=='\\': cur.append(text[i]); i+=1
                if i < len(text): cur.append(text[i]); i+=1
            if i < len(text): cur.append(text[i]); i+=1
            continue
        if c in "([{<": depth+=1
        elif c in ")]}>": depth-=1
        if c==sep and depth==0:
            part=''.join(cur).strip()
            if part: parts.append(part)
            cur=[]; i+=1; continue
        cur.append(c); i+=1
    part=''.join(cur).strip()
    if part: parts.append(part)
    return parts

def match_delim(src: str, start: int, open_ch: str, close_ch: str) -> int:
    depth=0; i=start; n=len(src)
    while i<n:
        c=src[i]
        if c=='"':
            i+=1
            while i<n and src[i]!='"':
                if src[i]=='\\': i+=1
                i+=1
            i+=1; continue
        if c=='/' and i+1<n and src[i+1]=='/':
            while i<n and src[i]!='\n': i+=1
            continue
        if c=='/' and i+1<n and src[i+1]=='*':
            i+=2
            while i+1<n and not (src[i]=='*' and src[i+1]=='/'): i+=1
            i+=2; continue
        if c==open_ch: depth+=1
        elif c==close_ch:
            depth-=1
            if depth==0: return i+1
        i+=1
    raise ValueError(f"unbalanced {open_ch}{close_ch}")

def parse_struct_body(body:str):
    fields=[]
    for raw in split_top_level(body):
        item=re.sub(r'^pub\s+','',raw.strip())
        if ':' not in item: continue
        name,ty=item.split(':',1); name=name.strip()
        if not name or name.startswith('//'): continue
        fields.append({"name":name,"type":normalize_type(ty)})
    return fields

def parse_enum_body(body:str):
    variants=[]
    for raw in split_top_level(body):
        item=re.sub(r'//.*','',raw.strip()).strip()
        if not item: continue
        m=re.match(r'^([A-Za-z_][A-Za-z0-9_]*)\s*(?:\((.*)\)|\{(.*)\})?\s*(?:=\s*(\d+))?', item, re.S)
        if not m: continue
        v:dict[str,Any]={"name":m.group(1)}
        if m.group(4) is not None: v["value"]=int(m.group(4))
        if m.group(2) is not None: v["fields"]=[normalize_type(x) for x in split_top_level(m.group(2))]
        elif m.group(3) is not None: v["fields"]=parse_struct_body(m.group(3))
        variants.append(v)
    return variants

def parse_impl_functions(src:str, contract_struct:str):
    functions:dict[str,dict[str,Any]]={}
    for m in re.finditer(r"#\[contractimpl[^\]]*\]" + ATTR_GAP + r"impl\s+([A-Za-z_][A-Za-z0-9_]*)\s*\{", src):
        if m.group(1)!=contract_struct: continue
        open_brace=src.index('{', m.start()); close=match_delim(src, open_brace, '{','}')
        block=src[open_brace+1:close-1]; i=0
        while True:
            fm=re.search(r"\bpub\s+fn\s+([A-Za-z_][A-Za-z0-9_]*)\s*\(", block[i:])
            if not fm: break
            name=fm.group(1); paren_pos=i+fm.end()-1
            paren_close=match_delim(block, paren_pos,'(',')')
            params_text=block[paren_pos+1:paren_close-1]; rest=block[paren_close:]
            brace=rest.find('{'); semi=rest.find(';')
            if brace==-1 and semi==-1: i=paren_close; continue
            end = brace if brace!=-1 and (semi==-1 or brace < semi) else semi
            sig_tail=rest[:end].strip(); output=""
            if sig_tail.startswith('->'): output=normalize_type(sig_tail[2:])
            inputs=[]
            for raw_param in split_top_level(params_text):
                p=re.sub(r'^mut\s+','',raw_param.strip())
                if ':' not in p: continue
                pname,pty=p.split(':',1); pname=pname.strip(); pty=normalize_type(pty)
                if pname=='env' or pty in ('Env','&Env'): continue
                inputs.append({"name":pname,"type":pty})
            fn={"name":name,"inputs":inputs,"output":output or "void"}
            existing=functions.get(name)
            if existing is None or json.dumps(fn,sort_keys=True) > json.dumps(existing,sort_keys=True): functions[name]=fn
            if brace==-1: i=paren_close+semi+1
            else:
                fn_open=paren_close+brace; fn_close=match_delim(block, fn_open,'{','}'); i=fn_close
    return [functions[n] for n in sorted(functions)]

def infer_type(expr:str)->str:
    e=re.sub(r"\.clone\(\)$","",expr.strip())
    if re.match(r'^Symbol::new\(|^symbol_short!\(', e): return 'symbol'
    if e.endswith('.address') or e in {'admin','player','caller','winner','to','from','token'}: return 'Address'
    if e in {'amount','buy_in','total_pot','rake','winnings','fee_bps','new_stack','balance','stake'}: return 'i128'
    if e in {'seat','table_id','hand_number','count','version','threshold','fee'}: return 'u32'
    return 'unknown'

def parse_contract_events(src:str):
    events:dict[str,dict[str,Any]]={}
    for m in re.finditer(r"#\[contractevent[^\]]*\]" + ATTR_GAP + r"pub\s+struct\s+([A-Za-z_][A-Za-z0-9_]*)\s*\{", src):
        name=m.group(1); open_brace=src.index('{',m.start()); close=match_delim(src,open_brace,'{','}')
        body=src[open_brace+1:close-1]; fields=parse_struct_body(body)
        topic=re.sub(r'(?<!^)(?=[A-Z])','_',name).lower()
        events[name]={"name":name,"source":"contractevent","topics":[{"index":0,"name":topic,"type":"symbol"}],"payload":{"format":"map","fields":fields}}
    for m in re.finditer(r"events\s*\(\s*\)\s*\.\s*publish\s*\(", src):
        open_paren=m.end()-1; close=match_delim(src,open_paren,'(',')')
        args=split_top_level(src[open_paren+1:close-1])
        if len(args)<2: continue
        topics_expr=args[0].strip(); data_expr=', '.join(args[1:]).strip()
        symbols=[a or b for a,b in SYMBOL_RE.findall(topics_expr)]
        if not symbols: continue
        event_name=symbols[0]; topics=[{"index":0,"name":event_name,"type":"symbol"}]
        inner=topics_expr
        if inner.startswith('(') and inner.endswith(')'): inner=inner[1:-1]
        for item in split_top_level(inner)[1:]:
            if SYMBOL_RE.fullmatch(item.strip()): continue
            topics.append({"index":len(topics),"expression":re.sub(r"\s+"," ",item.strip()),"type":infer_type(item)})
        if data_expr.startswith('(') and data_expr.endswith(')'):
            items=[{"expression":re.sub(r"\s+"," ",item.strip()),"type":infer_type(item)} for item in split_top_level(data_expr[1:-1])]
            payload={"format":"tuple","fields":items}
        else:
            payload={"format":"single","fields":[{"expression":re.sub(r"\s+"," ",data_expr.strip()),"type":infer_type(data_expr)}]}
        if event_name not in events:
            events[event_name]={"name":event_name,"source":"publish","topics":topics,"payload":payload}
    return [events[k] for k in sorted(events)]

def parse_contract(contract_dir:Path):
    cargo=(contract_dir/'Cargo.toml').read_text(); name_match=re.search(r'^name\s*=\s*"([^"]+)"', cargo, re.M)
    contract_name=name_match.group(1) if name_match else contract_dir.name
    lib_src=(contract_dir/'src/lib.rs').read_text()
    struct_match=re.search(r"#\[contract\]" + ATTR_GAP + r"pub\s+struct\s+([A-Za-z_][A-Za-z0-9_]*)", lib_src)
    contract_struct=struct_match.group(1) if struct_match else ""
    src_files=[p for p in sorted((contract_dir/'src').glob('*.rs')) if not p.name.endswith('_test.rs') and p.name!='test.rs' and not p.name.startswith('test_')]
    all_src='\n'.join(p.read_text() for p in src_files)
    types={}
    for m in re.finditer(r"#\[contracttype[^\]]*\]" + ATTR_GAP + r"pub\s+(struct|enum)\s+([A-Za-z_][A-Za-z0-9_]*)", all_src):
        kind,tname=m.group(1),m.group(2); open_pos=all_src.index('{',m.start()); close=match_delim(all_src,open_pos,'{','}'); body=all_src[open_pos+1:close-1]
        types[tname]={"kind":"struct","fields":parse_struct_body(body)} if kind=='struct' else {"kind":"enum","variants":parse_enum_body(body)}
    errors={}
    for m in re.finditer(r"#\[contracterror[^\]]*\]" + ATTR_GAP + r"pub\s+enum\s+([A-Za-z_][A-Za-z0-9_]*)", all_src):
        ename=m.group(1); open_pos=all_src.index('{',m.start()); close=match_delim(all_src,open_pos,'{','}'); body=all_src[open_pos+1:close-1]
        errors[ename]={"variants":parse_enum_body(body)}
    return {"schema":SCHEMA,"contract":contract_name,"contract_struct":contract_struct,"functions":parse_impl_functions(lib_src,contract_struct),"types":{k:types[k] for k in sorted(types)},"errors":{k:errors[k] for k in sorted(errors)},"events":parse_contract_events(all_src)}

def discover(root:Path):
    return [child for child in sorted((root/'contracts').iterdir()) if child.is_dir() and (child/'Cargo.toml').exists() and (child/'src/lib.rs').exists()]

def snapshots(root:Path):
    return {s['contract']:s for s in (parse_contract(d) for d in discover(root))}

def render(s): return json.dumps(s, indent=2) + "\n"

def diff(old,new):
    if old is None: return [f"- **{new['contract']}**: new snapshot"]
    lines=[]; contract=new['contract']
    def section(key,label):
        om, nm = old.get(key,{}), new.get(key,{})
        if isinstance(om,list): om={i.get('name',str(x)):i for x,i in enumerate(om)}
        if isinstance(nm,list): nm={i.get('name',str(x)):i for x,i in enumerate(nm)}
        for name in sorted(set(nm)-set(om)): lines.append(f"- **{contract}**: added {label} `{name}`")
        for name in sorted(set(om)-set(nm)): lines.append(f"- **{contract}**: removed {label} `{name}`")
        for name in sorted(set(om)&set(nm)):
            if om[name]!=nm[name]: lines.append(f"- **{contract}**: changed {label} `{name}`")
    section('functions','function'); section('types','type'); section('errors','error enum'); section('events','event')
    return lines

def main():
    ap=argparse.ArgumentParser(); g=ap.add_mutually_exclusive_group(); g.add_argument('--check',action='store_true'); g.add_argument('--update',action='store_true')
    ap.add_argument('--report',type=Path); ap.add_argument('--repo',type=Path,default=ROOT); args=ap.parse_args(); root=args.repo.resolve()
    snaps=snapshots(root); snap_dir=root/SNAPSHOT_DIR
    if args.update:
        snap_dir.mkdir(parents=True, exist_ok=True)
        for name,s in sorted(snaps.items()): (snap_dir/f"{name}.json").write_text(render(s)); print(f"wrote {SNAPSHOT_DIR}/{name}.json")
        for p in sorted(snap_dir.glob('*.json')):
            if p.stem not in snaps: p.unlink(); print(f"removed {SNAPSHOT_DIR/p.name}")
        return 0
    changed=[]
    for name,s in sorted(snaps.items()):
        p=snap_dir/f"{name}.json"
        if not p.exists(): changed.extend(diff(None,s)); continue
        if p.read_text()!=render(s):
            try: old=json.loads(p.read_text())
            except Exception: old=None
            changed.extend(diff(old,s))
    if snap_dir.exists():
        for p in sorted(snap_dir.glob('*.json')):
            if p.stem not in snaps: changed.append(f"- **{p.stem}**: removed snapshot")
    lines=["## Contract ABI snapshot check (Issue #990)",""]
    if changed:
        lines+=["### FAIL — ABI differs from committed snapshots","",*changed,"","Run `python3 scripts/contract_abi_snapshot.py --update` and commit `contracts/abi-snapshots/*.json`."]; rc=1
    else:
        lines.append(f"### PASS — {len(snaps)} contract snapshots match source ABI"); rc=0
    report='\n'.join(lines)+'\n'
    if args.report: args.report.write_text(report)
    print(report); return rc

if __name__=='__main__': raise SystemExit(main())
