#!/usr/bin/env python3
"""Polite, rate-limited fetcher for public Cailianpress (CLS) concept plates and constituents.
Saves normalized concept -> A-share constituent mappings (including `is_core`, `weight`, `assoc_desc`)
into `.local/cls_concepts.json` and `dx_v2.cls_concept_board`.
Strictly respects server responses and stops immediately on any rate-limit or access block.
"""
import argparse
import hashlib
import json
import os
import re
import subprocess
import sys
import time
import urllib.error
import urllib.parse
import urllib.request
from datetime import datetime, timedelta, timezone

UA = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36"

DEFAULT_NEWS_FEED_URL = os.environ.get("DX_NEWS_FEED_URL", "http://127.0.0.1:18040")

# Non-thematic CLS telegraph subject columns that never represent a concept plate.
NON_PLATE_SUBJECT_NAMES = {
    "盘面直播", "电报", "财联社早报", "午评", "收评", "复盘", "涨停分析",
    "连板股分析", "资金流向", "龙虎榜", "公告精选", "研报精选", "风口研报",
    "九点特供", "电报解读", "盘前必读", "要闻", "快讯", "深度", "公司",
    "宏观看点", "A股", "港股", "美股", "期货", "外汇", "债券", "基金",
}

# Headline hints that an article is tagging a real thematic market concept.
DISCOVERY_TITLE_HINTS = (
    "概念", "板块", "产业链", "题材", "震荡拉升", "走强", "涨停", "异动", "领涨", "大涨", "爆发",
)

# Baseline supplemental plates known to be active on CLS App / Subject pages even when omitted
# from the 398-plate `web_quote/plate/plate_list?type=concept` endpoint.
# Note: CLS binds subject 1545 ("海南自贸港") to `cls80013` ("海南", 27 stocks, has_industry=0),
# which appears in `type=all` rather than `type=concept`.
SEED_SUPPLEMENTAL_PLATES = [
    ("cls82571", "DeepSeek概念"),
    ("cls80013", "海南"),
]

NEXT_DATA_RE = re.compile(r'<script id="__NEXT_DATA__"[^>]*>(.*?)</script>', re.S)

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


def fetch_cls_plate_info(board_code: str) -> dict | None:
    url = (
        f"https://x-quote.cls.cn/web_quote/plate/info?"
        f"secu_code={board_code}&app=CailianpressWeb&os=web&sv=7.7.5"
    )
    data = fetch_json(url)
    d = data.get("data")
    return d if isinstance(d, dict) else None


def fetch_html_next_data(url: str) -> dict | None:
    req = urllib.request.Request(
        url,
        headers={
            "User-Agent": UA,
            "Referer": "https://www.cls.cn/",
            "Accept": "text/html,application/xhtml+xml,*/*",
        },
    )
    with urllib.request.urlopen(req, timeout=15) as r:
        if r.status != 200:
            return None
        html = r.read().decode("utf-8", "ignore")
    m = NEXT_DATA_RE.search(html)
    if not m:
        return None
    return json.loads(m.group(1))


def load_json_file(path: str, default: dict) -> dict:
    if not os.path.isfile(path):
        return dict(default)
    try:
        with open(path, encoding="utf-8") as f:
            obj = json.load(f)
        if isinstance(obj, dict):
            return obj
    except Exception:
        pass
    return dict(default)


def fetch_recent_cls_discovery_articles(
    news_feed_url: str,
    discover_days: int,
    max_articles: int,
) -> list[dict]:
    """Read recent CLS telegraph metadata from local news-feed-service to find active concept subjects."""
    if not news_feed_url or discover_days <= 0 or max_articles <= 0:
        return []
    now_utc = datetime.now(timezone.utc)
    from_utc = now_utc - timedelta(days=discover_days)
    fr = urllib.parse.quote(from_utc.strftime("%Y-%m-%dT%H:%M:%SZ"), safe="")
    to = urllib.parse.quote(now_utc.strftime("%Y-%m-%dT%H:%M:%SZ"), safe="")

    matched: list[dict] = []
    seen_ids: set[str] = set()
    base = news_feed_url.rstrip("/")
    for page in range(1, 25):
        url = f"{base}/v1/news/page?page={page}&pageSize=100&from={fr}&to={to}"
        try:
            with urllib.request.urlopen(url, timeout=8) as r:
                if r.status != 200:
                    break
                payload = json.loads(r.read().decode("utf-8"))
        except Exception as e:
            if page == 1:
                print(
                    f"[cls-concepts] 提示: news-feed-service ({base}) 不可达，跳过电报主题增量发现 ({e})",
                    file=sys.stderr,
                    flush=True,
                )
            break
        rows = payload.get("list") or []
        if not rows:
            break
        for row in rows:
            if str(row.get("source") or "").lower() != "cls":
                continue
            src_url = str(row.get("sourceUrl") or "").strip()
            if not src_url.startswith("https://www.cls.cn/detail/"):
                continue
            item_id = str(row.get("sourceItemId") or "").strip()
            if not item_id or item_id in seen_ids:
                continue
            title = str(row.get("title") or "").strip()
            if not title or not any(h in title for h in DISCOVERY_TITLE_HINTS):
                continue
            seen_ids.add(item_id)
            matched.append({"item_id": item_id, "source_url": src_url, "title": title})
            if len(matched) >= max_articles:
                return matched
        if len(rows) < 100:
            break
    return matched


def discover_supplemental_cls_plates(
    existing_codes: set[str],
    existing_names: set[str],
    excluded_non_concept_codes: set[str],
    prev_boards: list[dict],
    news_feed_url: str,
    discover_days: int,
    max_articles: int,
    cache_path: str,
) -> list[dict]:
    """Discover CLS concept plates omitted from `plate_list?type=concept` (e.g. `cls82571 DeepSeek概念`).

    Sources (strictly public, polite, cached):
      1. Previously synced supplemental plates in `.local/cls_concepts.json` (never drop once found).
      2. Baseline seed plates (`SEED_SUPPLEMENTAL_PLATES`).
      3. Recent CLS telegraphs from local `news-feed-service`: `detail/{id} -> subject/{sid} -> plate_symbol`.
    """
    cache = load_json_file(cache_path, {"seen_articles": [], "subjects": {}})
    seen_articles: set[str] = set(str(x) for x in (cache.get("seen_articles") or []))
    subject_cache: dict[str, dict] = cache.get("subjects") if isinstance(cache.get("subjects"), dict) else {}

    supplemental: dict[str, str] = {}

    def register_candidate(code: str, name: str) -> None:
        c = code.strip()
        n = name.strip()
        if (
            not c.startswith("cls8")
            or c in existing_codes
            or c in excluded_non_concept_codes
            or c in supplemental
        ):
            return
        supplemental[c] = n

    # 1. Retain previously discovered supplemental boards from last snapshot.
    for pb in prev_boards:
        code = str(pb.get("board_code") or "").strip()
        name = str(pb.get("board_name") or "").strip()
        if code and name and code not in existing_codes:
            register_candidate(code, name)

    # 2. Always include baseline seed plates if missing from plate_list.
    for code, name in SEED_SUPPLEMENTAL_PLATES:
        register_candidate(code, name)

    # 3. Also load any already-cached subject -> plate mappings.
    for info in subject_cache.values():
        if isinstance(info, dict):
            code = str(info.get("plate_symbol") or "").strip()
            name = str(info.get("plate_name") or "").strip()
            if code and name:
                register_candidate(code, name)

    # 4. Incrementally inspect new CLS telegraphs from local news-feed-service.
    articles = fetch_recent_cls_discovery_articles(news_feed_url, discover_days, max_articles)
    new_articles = [a for a in articles if a["item_id"] not in seen_articles]
    new_subjects: dict[str, str] = {}
    if new_articles:
        print(
            f"[cls-concepts] 1b/3 扫描 {len(new_articles)} 条新增财联社异动电报，增量发现 Web 列表漏采板块...",
            flush=True,
        )
        for art in new_articles:
            try:
                nd = fetch_html_next_data(art["source_url"])
            except urllib.error.HTTPError as e:
                print(
                    f"[cls-concepts] 主题发现 HTTP {e.code} on {art['source_url']}, stopping discovery politely.",
                    file=sys.stderr,
                    flush=True,
                )
                if e.code in (403, 429):
                    break
                continue
            except Exception:
                continue
            seen_articles.add(art["item_id"])
            detail = (((nd or {}).get("props") or {}).get("pageProps") or {}).get("articleDetail") or {}
            for subj in detail.get("subject") or []:
                sid = str(subj.get("id") or "").strip()
                sname = str(subj.get("name") or "").strip()
                if (
                    not sid
                    or not sname
                    or sid in subject_cache
                    or sname in NON_PLATE_SUBJECT_NAMES
                    or sname in existing_names
                ):
                    continue
                new_subjects[sid] = sname
            time.sleep(0.15)

    for sid, sname in new_subjects.items():
        try:
            nd = fetch_html_next_data(f"https://www.cls.cn/subject/{sid}")
        except urllib.error.HTTPError as e:
            print(
                f"[cls-concepts] 主题页 HTTP {e.code} on subject/{sid}, stopping discovery politely.",
                file=sys.stderr,
                flush=True,
            )
            if e.code in (403, 429):
                break
            continue
        except Exception:
            continue
        sdata = (((nd or {}).get("props") or {}).get("pageProps") or {}).get("data") or {}
        plate = sdata.get("plate") or {}
        psym = str(plate.get("plate_symbol") or "").strip()
        pname = str(plate.get("plate_name") or sname).strip()
        subject_cache[sid] = {
            "subject_name": sname,
            "plate_symbol": psym,
            "plate_name": pname,
            "checked_at": datetime.now(timezone.utc).isoformat(),
        }
        if psym.startswith("cls8"):
            register_candidate(psym, pname)
        time.sleep(0.18)

    # Persist discovery cache (keep latest 2000 article IDs to stay compact).
    trimmed_articles = sorted(seen_articles)[-2000:]
    try:
        with open(cache_path, "w", encoding="utf-8") as f:
            json.dump(
                {"seen_articles": trimmed_articles, "subjects": subject_cache},
                f,
                ensure_ascii=False,
                indent=2,
            )
    except Exception as e:
        print(f"[cls-concepts] 警告: 无法写入主题发现缓存 ({e})", file=sys.stderr, flush=True)

    # Verify each supplemental plate via `plate/info` to ensure it is an active concept plate (not industry).
    verified: list[dict] = []
    for code, fallback_name in sorted(supplemental.items()):
        try:
            info = fetch_cls_plate_info(code)
        except urllib.error.HTTPError as e:
            if e.code in (403, 429):
                print(
                    f"[cls-concepts] 校验补充板块 HTTP {e.code} on {code}, stopping politely.",
                    file=sys.stderr,
                    flush=True,
                )
                break
            continue
        except Exception:
            continue
        if not info or not info.get("has_stocks"):
            continue
        if int(info.get("has_industry") or 0) != 0:
            continue
        name = str(info.get("secu_name") or fallback_name).strip()
        if not name:
            continue
        verified.append({"board_code": code, "board_name": name, "plate_type": "concept_supplemental"})
        time.sleep(0.15)
    return verified


def board_content_hash(b: dict) -> str:
    hash_payload = json.dumps(
        {
            "board_code": b["board_code"],
            "board_name": b["board_name"],
            "is_thematic_concept": b["is_thematic_concept"],
            "members": b["members"],
        },
        ensure_ascii=False,
        separators=(",", ":"),
        sort_keys=True,
    )
    return hashlib.sha256(hash_payload.encode("utf-8")).hexdigest()


def parse_args() -> argparse.Namespace:
    ap = argparse.ArgumentParser(description="Sync public CLS concept plates + supplemental subject plates.")
    ap.add_argument(
        "--news-feed-url",
        default=DEFAULT_NEWS_FEED_URL,
        help="Local news-feed-service URL for incremental CLS subject discovery.",
    )
    ap.add_argument(
        "--discover-days",
        type=int,
        default=21,
        help="Lookback days of CLS telegraphs to scan for missing concept plates (0 disables).",
    )
    ap.add_argument(
        "--max-discover-articles",
        type=int,
        default=80,
        help="Max CLS telegraph pages to inspect per run during incremental discovery.",
    )
    return ap.parse_args()


def main() -> None:
    args = parse_args()
    os.makedirs(".local", exist_ok=True)
    out_path = ".local/cls_concepts.json"
    diff_path = ".local/cls_concepts_diff.json"
    audit_path = ".local/cls_concepts_sync_audit.jsonl"
    subject_cache_path = ".local/cls_subject_cache.json"

    prev_boards: list[dict] = []
    prev_hashes: dict[str, tuple[str, str]] = {}
    if os.path.isfile(out_path):
        try:
            with open(out_path, encoding="utf-8") as f:
                prev_boards = json.load(f).get("boards") or []
            for pb in prev_boards:
                code = pb.get("board_code")
                if code:
                    prev_hashes[code] = (str(pb.get("board_name") or ""), board_content_hash(pb))
        except Exception as e:
            print(f"[cls-concepts] 警告: 无法读取上次快照用于 diff ({e})", file=sys.stderr, flush=True)

    print("[cls-concepts] 1/3 拉取财联社公开概念板块列表...", flush=True)
    boards = fetch_all_cls_plates("concept")
    concept_codes = {b["board_code"] for b in boards}
    concept_names = {b["board_name"] for b in boards}

    # Fetch `type=all` once (1 extra call via page=20) so we can exclude industry/province plates cleanly,
    # while keeping explicitly seeded thematic plates exempt.
    seed_codes = {c for c, _ in SEED_SUPPLEMENTAL_PLATES}
    excluded_non_concept: set[str] = set()
    try:
        all_plates = fetch_all_cls_plates("all")
        excluded_non_concept = ({b["board_code"] for b in all_plates} - concept_codes) - seed_codes
    except Exception:
        pass

    supplemental = discover_supplemental_cls_plates(
        existing_codes=concept_codes,
        existing_names=concept_names,
        excluded_non_concept_codes=excluded_non_concept,
        prev_boards=prev_boards,
        news_feed_url=args.news_feed_url,
        discover_days=args.discover_days,
        max_articles=args.max_discover_articles,
        cache_path=subject_cache_path,
    )
    if supplemental:
        supp_preview = ", ".join(f"{b['board_name']}({b['board_code']})" for b in supplemental[:12])
        print(
            f"[cls-concepts] 补充发现 {len(supplemental)} 个 Web 列表漏采概念板块: {supp_preview}",
            flush=True,
        )
        boards.extend(supplemental)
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
            "plate_type": b.get("plate_type", "concept"),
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

    # Compute deterministic diff against previous snapshot for incremental KP sync + audit log.
    new_hashes = {b["board_code"]: (b["board_name"], board_content_hash(b)) for b in results}
    added_codes = sorted(c for c in new_hashes if c not in prev_hashes)
    removed_codes = sorted(c for c in prev_hashes if c not in new_hashes)
    changed_codes = sorted(
        c for c in new_hashes if c in prev_hashes and new_hashes[c][1] != prev_hashes[c][1]
    )
    diff_payload = {
        "captured_at": captured_at,
        "total_boards": len(results),
        "thematic_boards": thematic_cnt,
        "added_count": len(added_codes),
        "changed_count": len(changed_codes),
        "removed_count": len(removed_codes),
        "added_boards": [{"board_code": c, "board_name": new_hashes[c][0]} for c in added_codes],
        "changed_codes": changed_codes,
        "removed_boards": [{"board_code": c, "board_name": prev_hashes[c][0]} for c in removed_codes],
    }
    with open(diff_path, "w", encoding="utf-8") as f:
        json.dump(diff_payload, f, ensure_ascii=False, indent=2)
    with open(audit_path, "a", encoding="utf-8") as f:
        f.write(
            json.dumps(
                {
                    "captured_at": captured_at,
                    "total_boards": len(results),
                    "thematic_boards": thematic_cnt,
                    "total_member_links": total_links,
                    "added": len(added_codes),
                    "changed": len(changed_codes),
                    "removed": len(removed_codes),
                    "sample_added": [new_hashes[c][0] for c in added_codes[:10]],
                },
                ensure_ascii=False,
            )
            + "\n"
        )
    print(
        f"[cls-concepts] 2/3 已保存至 {out_path}（总板块 {len(results)}，有效主题概念 {thematic_cnt}，"
        f"新增 {len(added_codes)} / 变更 {len(changed_codes)} / 移除 {len(removed_codes)}）。",
        flush=True,
    )

    print("[cls-concepts] 3/3 写入 dx_v2.cls_concept_board...", flush=True)
    sql_lines = ["BEGIN;"]
    for b in results:
        if not b["members"]:
            continue
        members_str = json.dumps(b["members"], ensure_ascii=False, separators=(",", ":"), sort_keys=True)
        rhash = board_content_hash(b)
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
    db_url = os.environ.get("DATABASE_URL", "").strip()
    if db_url:
        cmd = ["psql", db_url, "-v", "ON_ERROR_STOP=1", "-q"]
    else:
        pg_container = os.environ.get("DX_PG_CONTAINER", "").strip()
        if not pg_container:
            print(
                "[cls-concepts] 错误：未设置 DATABASE_URL（或显式指定 DX_PG_CONTAINER）。",
                file=sys.stderr,
            )
            sys.exit(1)
        cmd = ["docker", "exec", "-i", pg_container, "psql", "-U", "postgres", "-d", "dx_v2", "-v", "ON_ERROR_STOP=1", "-q"]
    proc = subprocess.run(
        cmd,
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
