#!/usr/bin/env python3
"""Sync CLS concept profiles (`cn_themes`) and core member descriptions (`cn_theme_members`)
into `knowledge-platform` strictly via its public HTTP API (127.0.0.1:18090).

Zero internal ports (18081/18082/18083/18030) are touched.
"""
import argparse
import concurrent.futures
import json
import sys
import time
import urllib.error
import urllib.request

EXTRA_ALIASES = {
    "CPO": ["光模块", "共封装光学", "800G", "1.6T", "硅光", "光互连"],
    "液冷IDC": ["液冷", "液冷服务器", "浸没式液冷", "数据中心散热"],
    "低空经济": ["eVTOL", "飞行汽车", "低空", "无人机物流"],
    "AI模型": ["大模型", "DeepSeek", "GPT", "Claude", "Gemini", "通义千问", "豆包"],
    "AI智能体": ["Agent", "智能体", "AI Agent"],
    "可控核聚变": ["核聚变", "人造太阳", "托卡马克"],
    "商业航天": ["商业火箭", "星链", "千帆星座", "卫星互联网", "可回收火箭"],
    "人形机器人": ["具身智能", "宇树", "Optimus", "灵巧手", "行星滚柱丝杠", "减速器"],
    "固态电池": ["半固态电池", "全固态电池", "硫化物电解质", "固态电解质"],
    "算力芯片": ["AI芯片", "国产算力", "GPU", "ASIC", "算力基础设施"],
    "华为昇腾": ["昇腾", "Ascend", "鲲鹏", "昇腾AI", "华为算力"],
    "华为鸿蒙": ["鸿蒙", "HarmonyOS", "纯血鸿蒙", "开源鸿蒙"],
    "华为海思": ["海思", "麒麟芯片", "海思芯片"],
    "华为云": ["盘古大模型", "华为云生态"],
    "存储器": ["存储芯片", "HBM", "DRAM", "NAND", "闪存", "存储模组"],
    "AI眼镜": ["智能眼镜", "AR眼镜"],
    "脑机接口": ["脑机", "BCI"],
    "量子科技": ["量子计算", "量子通信", "量子芯片"],
    "创新药": ["GLP-1", "ADC药物", "双抗", "出海BD"],
    "存储芯片": ["HBM", "DRAM", "NAND", "闪存", "存储模组"],
    "光刻机": ["EUV", "DUV", "光刻胶", "半导体设备"],
}


def http_json(method: str, url: str, payload: dict | None = None, timeout: float = 30.0) -> tuple[int, dict]:
    data = None if payload is None else json.dumps(payload, ensure_ascii=False).encode("utf-8")
    req = urllib.request.Request(
        url,
        data=data,
        method=method,
        headers={"Content-Type": "application/json", "Accept": "application/json"},
    )
    try:
        with urllib.request.urlopen(req, timeout=timeout) as r:
            raw = r.read().decode("utf-8", "replace")
            return r.status, (json.loads(raw) if raw.strip() else {})
    except urllib.error.HTTPError as e:
        raw = e.read().decode("utf-8", "replace")
        try:
            body = json.loads(raw)
        except Exception:
            body = {"raw": raw[:300]}
        return e.code, body


def upsert_document(base_url: str, corpus: str, doc_id: str, doc: dict) -> str:
    url = f"{base_url}/v1/corpora/{corpus}/documents/{doc_id}"
    code, body = http_json("PUT", url, doc)
    if code in (200, 201):
        return "ok"
    if code == 409:
        # Already exists — fetch current version and update idempotently
        gcode, gbody = http_json("GET", url)
        if gcode == 200:
            ver = gbody.get("version") or (gbody.get("head") or {}).get("version") or 1
            doc2 = dict(doc)
            doc2["expected_version"] = int(ver)
            c2, b2 = http_json("PUT", url, doc2)
            if c2 in (200, 201):
                return "updated"
            raise RuntimeError(f"update {corpus}/{doc_id} failed HTTP {c2}: {b2}")
    raise RuntimeError(f"put {corpus}/{doc_id} failed HTTP {code}: {body}")


def is_fine_grained_board(b: dict) -> bool:
    members = b.get("members") or []
    flag = b.get("is_thematic_concept")
    if flag is False:
        return False
    return 3 <= len(members) <= 400


def delete_document_if_present(base_url: str, corpus: str, doc_id: str) -> bool:
    url = f"{base_url}/v1/corpora/{corpus}/documents/{doc_id}"
    gcode, gbody = http_json("GET", url)
    if gcode != 200:
        return False
    ver = gbody.get("version") or (gbody.get("head") or {}).get("version") or 1
    dcode, dbody = http_json("DELETE", url, {"expected_version": int(ver)})
    if dcode not in (200, 202, 404, 410):
        raise RuntimeError(f"delete {corpus}/{doc_id} HTTP {dcode}: {dbody}")
    return True


def build_theme_docs(boards: list[dict]) -> list[tuple[str, dict]]:
    out = []
    for b in boards:
        if not is_fine_grained_board(b):
            continue
        code = b["board_code"]
        name = b["board_name"]
        aliases = EXTRA_ALIASES.get(name, [])
        members = b.get("members") or []
        core = [m for m in members if m.get("is_core") and (m.get("assoc_desc") or "").strip()]
        chosen = core[:10]
        if len(chosen) < 6:
            seen = {m["code"] for m in chosen}
            for m in members:
                if m["code"] not in seen and (m.get("assoc_desc") or "").strip():
                    chosen.append(m)
                    seen.add(m["code"])
                if len(chosen) >= 8:
                    break
        lines = [f"概念板块：{name}（代码 {code}）"]
        if aliases:
            lines.append("相关术语与别名：" + "、".join(aliases))
        if chosen:
            lines.append("核心成分与主营业务范围：")
            for m in chosen:
                desc = (m.get("assoc_desc") or "").strip().replace("\n", " ")[:110]
                lines.append(f"- {m['name']}({m['code']}): {desc}")
        text = "\n".join(lines)[:1600]
        out.append((
            code,
            {
                "title": f"{name} ({code})"[:80],
                "source_uri": f"cls://concept/{code}",
                "text": text,
                "expected_version": 0,
                "metadata": {"language": "zh", "source": "cls_concept"},
            },
        ))
    return out


def build_member_docs(boards: list[dict]) -> list[tuple[str, dict]]:
    out = []
    for b in boards:
        if not is_fine_grained_board(b):
            continue
        code = b["board_code"]
        name = b["board_name"]
        members = b.get("members") or []
        picked = []
        seen = set()
        # Include ALL `is_core` core members without truncating at 20!
        for m in members:
            if m.get("is_core") and m["code"] not in seen:
                picked.append(m)
                seen.add(m["code"])
        # For smaller boards with < 10 core members, backfill up to 10 with assoc_desc.
        for m in members:
            if len(picked) >= 10:
                break
            if m["code"] not in seen and (m.get("assoc_desc") or "").strip():
                picked.append(m)
                seen.add(m["code"])
        for m in picked:
            sec = m["code"]
            doc_id = f"{code}__{sec.replace('.', '_')}"
            desc = (m.get("assoc_desc") or "").strip()
            role = "核心成分股" if m.get("is_core") else "成分股"
            text = (
                f"标的：{m['name']}（{sec}）\n"
                f"所属概念：{name}（{code}，{role}）\n"
                f"主营业务与概念关联逻辑：{desc or name}"
            )
            out.append((
                doc_id,
                {
                    "title": f"{m['name']}({sec})·{name}"[:80],
                    "source_uri": f"cls://concept/{code}/stock/{sec}",
                    "text": text[:1200],
                    "expected_version": 0,
                    "metadata": {"language": "zh", "source": code},
                },
            ))
    return out


def ensure_vector_index_ready(base_url: str, corpus: str, gen_name: str = "e5-v1", profile: str = "e5_v1") -> None:
    url = f"{base_url}/v1/corpora/{corpus}/vector-indexes"
    code, body = http_json("POST", url, {"name": gen_name, "embedding_profile": profile})
    if code not in (200, 201, 202, 409):
        raise RuntimeError(f"create vector index {corpus}/{gen_name} HTTP {code}: {body}")
    print(f"[kp-sync] {corpus}: vector index '{gen_name}' ensured (HTTP {code}), waiting for readiness...", flush=True)

    status_url = f"{url}/{gen_name}"
    for i in range(600):
        sc, sb = http_json("GET", status_url)
        if sc != 200:
            time.sleep(1.0)
            continue
        cur = sb.get("current") or {}
        ready = bool(sb.get("ready"))
        active = bool(sb.get("active"))
        disc = sb.get("discovery_task") or {}
        if not ready and disc.get("state") == "failed" and disc.get("id") and disc.get("version"):
            rc, rb = http_json(
                "POST",
                f"{base_url}/v1/corpora/{corpus}/index-tasks/{disc['id']}/retry",
                {"expected_version": disc["version"], "rescan": True},
            )
            print(f"[kp-sync] {corpus}: retried failed discovery_task (HTTP {rc})", flush=True)
        if i % 10 == 0 or ready:
            print(
                f"[kp-sync] {corpus}/{gen_name}: docs={cur.get('live_documents')} "
                f"ack={cur.get('acknowledged_chunks')}/{cur.get('expected_chunks')} ready={ready} active={active}",
                flush=True,
            )
        if ready:
            if not active:
                act_ver = sb.get("activation_version")
                ac, ab = http_json("POST", f"{status_url}/activate", {"expected_version": act_ver})
                if ac not in (200, 201, 202):
                    raise RuntimeError(f"activate {corpus}/{gen_name} HTTP {ac}: {ab}")
                print(f"[kp-sync] {corpus}/{gen_name}: activated (HTTP {ac})", flush=True)
            return
        time.sleep(1.5)
    raise TimeoutError(f"{corpus}/{gen_name} did not become ready in time")


def sync_corpus(base_url: str, corpus: str, docs: list[tuple[str, dict]], workers: int) -> None:
    t0 = time.time()
    ok = 0
    failed = 0
    batch_size = 50
    import_url = f"{base_url}/v1/corpora/{corpus}/documents:import"
    print(f"[kp-sync] bulk syncing {len(docs)} docs -> {corpus} (batch={batch_size})...", flush=True)
    for start in range(0, len(docs), batch_size):
        chunk = docs[start : start + batch_size]
        payload = [{"document_id": doc_id, "document": doc} for doc_id, doc in chunk]
        code, body = http_json("POST", import_url, payload, timeout=60.0)
        if code in (200, 201, 202) and isinstance(body, list):
            for item, (doc_id, doc) in zip(body, chunk):
                st = item.get("status")
                if st in (200, 201, 202):
                    ok += 1
                elif st == 409:
                    try:
                        upsert_document(base_url, corpus, doc_id, doc)
                        ok += 1
                    except Exception as e:
                        failed += 1
                        if failed <= 5:
                            print(f"[kp-sync] WARN: {e}", file=sys.stderr, flush=True)
                else:
                    failed += 1
                    if failed <= 5:
                        print(f"[kp-sync] WARN item {doc_id} HTTP {st}: {item.get('error')}", file=sys.stderr, flush=True)
        else:
            # Fallback to single upserts for this batch if needed
            for doc_id, doc in chunk:
                try:
                    upsert_document(base_url, corpus, doc_id, doc)
                    ok += 1
                except Exception as e:
                    failed += 1
                    if failed <= 5:
                        print(f"[kp-sync] WARN: {e}", file=sys.stderr, flush=True)
        done = min(start + batch_size, len(docs))
        if done % 500 == 0 or done == len(docs):
            print(f"[kp-sync] {corpus}: {done}/{len(docs)} (ok={ok}, failed={failed}, {time.time()-t0:.1f}s)", flush=True)
    if failed > 0:
        raise RuntimeError(f"{corpus} had {failed} failed document upserts")
    ensure_vector_index_ready(base_url, corpus)


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("--kp-url", default="http://127.0.0.1:18090")
    ap.add_argument("--concepts-file", default=".local/cls_concepts.json")
    ap.add_argument("--workers", type=int, default=4)
    ap.add_argument("--only", choices=["all", "themes", "members"], default="all")
    args = ap.parse_args()

    with open(args.concepts_file, encoding="utf-8") as f:
        boards = json.load(f)["boards"]

    base = args.kp_url.rstrip("/")
    excluded = [b for b in boards if not is_fine_grained_board(b)]
    if args.only in ("all", "themes"):
        deleted = 0
        for b in excluded:
            if delete_document_if_present(base, "cn_themes", b["board_code"]):
                deleted += 1
        print(f"[kp-sync] deleted {deleted} oversized mega-bucket boards from cn_themes", flush=True)
        sync_corpus(base, "cn_themes", build_theme_docs(boards), args.workers)
    if args.only in ("all", "members"):
        sync_corpus(base, "cn_theme_members", build_member_docs(boards), args.workers)


if __name__ == "__main__":
    main()
