#!/usr/bin/env python3
"""Polite, rate-limited fetcher for public Cailianpress (CLS) concept plates and constituents.
Saves normalized concept -> A-share constituent mappings (including `is_core`, `weight`, `assoc_desc`)
into `.local/cls_concepts.json` and `dx_v2.cls_concept_board`.
Strictly respects server responses and stops immediately on any rate-limit or access block.
"""
import hashlib
import json
import os
import subprocess
import sys
import time
import urllib.error
import urllib.request
from datetime import datetime, timezone

UA = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36"

PSEUDO_SUBSTRINGS = (
    "昨日", "连板", "涨停", "触板", "炸板", "首板", "融资融券", "深股通", "沪股通",
    "富时", "MSCI", "标普", "重仓", "证金", "汇金", "转债", "HS300", "上证50",
    "上证180", "中证500", "中证1000", "创业板综", "科创50", "百元股", "低价股",
    "破净", "破发", "微盘", "ST", "退市", "预盈", "预亏", "高送转", "送转",
    "AB股", "AH股", "次新股", "茅指数", "宁组合", "龙虎榜", "定增", "回购",
    "股权激励", "员工持股", "解禁", "高股息精选",
)


def is_thematic_concept(name: str, member_count: int) -> bool:
    if not name or member_count < 3 or member_count > 400:
        return False
    for sub in PSEUDO_SUBSTRINGS:
        if sub in name:
            return False
    return True


def normalize_secu_code(raw: str) -> str | None:
    s = raw.strip().lower()
    if len(s) == 8 and s[:2] in ("sh", "sz", "bj") and s[2:].isdigit():
        return f"{s[2:]}.{s[:2].upper()}"
    return None


def fetch_json(url: str) -> dict:
    req = urllib.request.Request(
        url,
        headers={
            "User-Agent": UA,
            "Referer": "https://www.cls.cn/",
            "Accept": "application/json, text/plain, */*",
        },
    )
    with urllib.request.urlopen(req, timeout=15) as r:
        if r.status != 200:
            raise RuntimeError(f"HTTP {r.status}")
        data = json.loads(r.read().decode("utf-8"))
    if not isinstance(data, dict) or data.get("code") != 200:
        raise RuntimeError(f"API error code={data.get('code')} msg={data.get('msg')}")
    return data


def fetch_all_cls_plates(plate_type: str = "concept") -> list[dict]:
    plates = []
    seen = set()
    page = 1
    while page <= 40:
        url = (
            f"https://x-quote.cls.cn/web_quote/plate/plate_list?"
            f"app=CailianpressWeb&os=web&page={page}&rever=1&sv=7.7.5&type={plate_type}&way=change"
        )
        data = fetch_json(url)
        d = data.get("data") or {}
        rows = d.get("plate_data") or []
        if not rows:
            break
        added = 0
        for row in rows:
            code = str(row.get("secu_code") or "").strip()
            name = str(row.get("secu_name") or "").strip()
            if code and name and code not in seen:
                seen.add(code)
                plates.append({"board_code": code, "board_name": name, "plate_type": plate_type})
                added += 1
        if d.get("is_all") == 1 or added == 0:
            break
        page += 1
        time.sleep(0.15)
    return plates


def fetch_cls_stocks(board_code: str) -> list[dict]:
    url = (
        f"https://x-quote.cls.cn/web_quote/plate/stocks?"
        f"secu_code={board_code}&app=CailianpressWeb&os=web&sv=7.7.5"
    )
    data = fetch_json(url)
    stocks = (data.get("data") or {}).get("stocks") or []
    out = []
    seen = set()
    for st in stocks:
        norm = normalize_secu_code(str(st.get("secu_code") or ""))
        if not norm or norm in seen:
            continue
        seen.add(norm)
        out.append({
            "code": norm,
            "name": str(st.get("secu_name") or "").strip(),
            "is_core": bool(st.get("is_core")),
            "weight": int(st.get("weight") or 0),
            "assoc_desc": str(st.get("assoc_desc") or "").strip()[:240],
        })
    return out


def main() -> None:
    os.makedirs(".local", exist_ok=True)
    out_path = ".local/cls_concepts.json"
    print("[cls-concepts] 1/3 拉取财联社公开概念板块列表...", flush=True)
    boards = fetch_all_cls_plates("concept")
    print(f"[cls-concepts] 共获取 {len(boards)} 个财联社概念板块。开始低频拉取成分股与核心标的定义...", flush=True)

    captured_at = datetime.now(timezone.utc).isoformat()
    results = []
    thematic_cnt = 0
    total_links = 0
    for idx, b in enumerate(boards, 1):
        code = b["board_code"]
        name = b["board_name"]
        try:
            members = fetch_cls_stocks(code)
        except urllib.error.HTTPError as e:
            print(f"[cls-concepts] HTTP {e.code} on {code} {name}, stopping politely.", file=sys.stderr, flush=True)
            if e.code in (403, 429):
                sys.exit(2)
            continue
        except Exception as e:
            print(f"[cls-concepts] 警告: {code} {name} 拉取失败 ({e})", file=sys.stderr, flush=True)
            time.sleep(0.5)
            continue

        thematic = is_thematic_concept(name, len(members))
        if thematic:
            thematic_cnt += 1
        total_links += len(members)
        results.append({
            "board_code": code,
            "board_name": name,
            "plate_type": "concept",
            "is_thematic_concept": thematic,
            "member_count": len(members),
            "core_count": sum(1 for m in members if m["is_core"]),
            "members": members,
        })
        if idx % 50 == 0 or idx == len(boards):
            print(f"[cls-concepts] 进度 {idx}/{len(boards)} (有效主题概念 {thematic_cnt} 个，累计映射 {total_links} 条)", flush=True)
        time.sleep(0.15)

    payload = {
        "source": "cls.public.concept",
        "captured_at": captured_at,
        "disclosure": "current_concept_snapshot_no_historical_inclusion_dates_exploratory_only",
        "total_boards": len(results),
        "thematic_boards": thematic_cnt,
        "total_member_links": total_links,
        "boards": results,
    }
    with open(out_path, "w", encoding="utf-8") as f:
        json.dump(payload, f, ensure_ascii=False, indent=2)
    print(f"[cls-concepts] 2/3 已保存至 {out_path}（总板块 {len(results)}，有效主题概念 {thematic_cnt}，映射 {total_links} 条）。", flush=True)

    print("[cls-concepts] 3/3 写入 dx_v2.cls_concept_board...", flush=True)
    sql_lines = ["BEGIN;"]
    for b in results:
        if not b["members"]:
            continue
        members_str = json.dumps(b["members"], ensure_ascii=False, separators=(",", ":"), sort_keys=True)
        hash_payload = json.dumps({
            "board_code": b["board_code"],
            "board_name": b["board_name"],
            "is_thematic_concept": b["is_thematic_concept"],
            "members": b["members"],
        }, ensure_ascii=False, separators=(",", ":"), sort_keys=True)
        rhash = hashlib.sha256(hash_payload.encode("utf-8")).hexdigest()
        bcode = b["board_code"].replace("'", "''")
        bname = b["board_name"].replace("'", "''")
        thematic_sql = "true" if b["is_thematic_concept"] else "false"
        members_sql = members_str.replace("'", "''")
        sql_lines.append(
            f"INSERT INTO cls_concept_board("
            f"board_code, board_name, is_thematic_concept, member_count, core_count, "
            f"members, content_hash, captured_at, updated_at"
            f") VALUES ("
            f"'{bcode}', '{bname}', {thematic_sql}, {b['member_count']}, {b['core_count']}, "
            f"'{members_sql}'::jsonb, '{rhash}', '{captured_at}', clock_timestamp()"
            f") ON CONFLICT (board_code) DO UPDATE SET "
            f"board_name = EXCLUDED.board_name, "
            f"is_thematic_concept = EXCLUDED.is_thematic_concept, "
            f"member_count = EXCLUDED.member_count, "
            f"core_count = EXCLUDED.core_count, "
            f"members = EXCLUDED.members, "
            f"content_hash = EXCLUDED.content_hash, "
            f"captured_at = EXCLUDED.captured_at, "
            f"updated_at = clock_timestamp();"
        )
    sql_lines.append("COMMIT;")
    pg_container = os.environ.get("DX_PG_CONTAINER", "touyan-postgres-1")
    proc = subprocess.run(
        ["docker", "exec", "-i", pg_container, "psql", "-U", "postgres", "-d", "dx_v2", "-v", "ON_ERROR_STOP=1", "-q"],
        input="\n".join(sql_lines),
        text=True,
        capture_output=True,
    )
    if proc.returncode != 0:
        print(f"[cls-concepts] DB 写入失败: {proc.stderr}", file=sys.stderr)
        sys.exit(1)
    print("[cls-concepts] 全部完成！财联社公开概念板块与成分股已落库 dx_v2。", flush=True)


if __name__ == "__main__":
    main()
