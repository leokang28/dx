#!/usr/bin/env python3
"""
DX 个人交易宪章 v1.0 交割单自动体检与晋级闸门审核工具

用途：
  从券商导出的历史交割单（GB18030/GBK/UTF-8 制表符文本 .xls/.tsv）还原精确闭环交易，
  结合只读行情库（ifind_db，可选）自动审计每笔交易是否违背《个人交易宪章 v1.0》，
  输出合规交易 vs 破戒交易对比、破戒明细清单，以及 Stage 1/2/3 扩仓晋级闸门判定。

用法：
  python3 scripts/audit-ledger.py ~/Downloads/20250102.xls --since 2026-12-22 --stage 1
  python3 scripts/audit-ledger.py ~/Downloads/20250102.xls --stage 1 --no-db
"""

from __future__ import annotations

import argparse
import csv
import io
import os
import re
import subprocess
import sys
from collections import Counter, defaultdict
from datetime import datetime
from decimal import Decimal
from pathlib import Path
from statistics import mean, median

STAGE_RULES = {
    1: {
        "name": "Stage 1 · 验证期 (30%进攻 / 10%温度计 / 0%空仓)",
        "min_trades": 30,
        "min_pf": 1.30,
        "max_severe_rate": 0.05,
        "max_dd_pct": 10.0,
        "min_profit_cushion_pct": 0.0,
        "next_stage": "Stage 2 · 扩仓期 (60% / 单票≤50%)",
    },
    2: {
        "name": "Stage 2 · 扩仓期 (60%进攻 / 10%温度计 / 0%空仓)",
        "min_trades": 30,
        "min_pf": 1.40,
        "max_severe_rate": 0.03,
        "max_dd_pct": 8.0,
        "min_profit_cushion_pct": 10.0,
        "next_stage": "Stage 3 · 成熟进攻期 (主升80~100% / 单票≤50%)",
    },
    3: {
        "name": "Stage 3 · 成熟进攻期 (80~100% / 单票≤50%)",
        "min_trades": 30,
        "min_pf": 1.40,
        "max_severe_rate": 0.02,
        "max_dd_pct": 10.0,
        "min_profit_cushion_pct": 0.0,
        "next_stage": "持续稳定复利（守住回撤与零破戒底线）",
    },
}


def D(val: str | None) -> Decimal:
    s = (val or "").strip()
    return Decimal(s) if s else Decimal("0")


def to_ts_code(code: str) -> str:
    if code.startswith(("6", "9")):
        return f"{code}.SH"
    if code.startswith(("8", "4", "92")):
        return f"{code}.BJ"
    return f"{code}.SZ"


def limit_thresh(code: str, name: str = "") -> float:
    if code.startswith(("8", "4", "92")):
        return 0.30
    if code.startswith(("30", "68")):
        return 0.20
    if "ST" in name:
        return 0.05
    return 0.10


def parse_dt_flex(d_raw: str, t_raw: str) -> tuple[datetime, str, str]:
    ds = d_raw.strip().strip('"')
    for fmt in ("%Y%m%d", "%Y-%m-%d", "%Y/%m/%d"):
        try:
            d_obj = datetime.strptime(ds, fmt)
            break
        except ValueError:
            continue
    else:
        raise ValueError(f"无法解析成交日期: {d_raw!r}")
    ts = (t_raw or "09:30:00").strip().strip('"')
    for tfmt in ("%H:%M:%S", "%H:%M", "%H%M%S"):
        try:
            t_obj = datetime.strptime(ts, tfmt).time()
            break
        except ValueError:
            continue
    else:
        t_obj = datetime.strptime("09:30:00", "%H:%M:%S").time()
    return datetime.combine(d_obj.date(), t_obj), d_obj.strftime("%Y%m%d"), t_obj.strftime("%H:%M:%S")


def board_label(code: str) -> str:
    if code.startswith("30"):
        return "创业板(20cm)"
    if code.startswith("68"):
        return "科创板(20cm)"
    if code.startswith("00"):
        return "深主板(10cm)"
    if code.startswith("60"):
        return "沪主板(10cm)"
    return f"其他({code[:2]})"


def read_ledger_text(path: Path) -> str:
    raw = path.read_bytes()
    for enc in ("utf-8-sig", "gb18030", "gbk", "utf-16", "utf-8"):
        try:
            txt = raw.decode(enc)
            if "成交日期" in txt[:512] or "证券代码" in txt[:512]:
                return txt
        except UnicodeDecodeError:
            continue
    raise RuntimeError(f"无法识别交割单编码或缺少标准字段(成交日期/证券代码): {path}")


def parse_rows(path: Path) -> list[dict]:
    txt = read_ledger_text(path)
    lines = [l for l in txt.splitlines() if l.strip()]
    if len(lines) < 2:
        return []
    delim = "\t" if "\t" in lines[0] else ","
    reader = csv.reader(io.StringIO("\n".join(lines)), delimiter=delim)
    raw_header = next(reader, None)
    if not raw_header:
        return []
    header = [c.strip().strip('"') for c in raw_header]
    rows = []
    for idx, cols in enumerate(reader):
        if not cols:
            continue
        cleaned = [c.strip().strip('"') for c in cols]
        row = dict(zip(header, cleaned))
        row["_orig_idx"] = idx
        rows.append(row)
    # 券商导出常按日期正序、同日倒序排列；按 (日期, 时间, -原行号) 严格还原时序
    rows.sort(key=lambda r: (r.get("成交日期", "").replace("-", "").replace("/", ""), r.get("成交时间", ""), -r["_orig_idx"]))
    return rows


BUY_OPS = {"证券买入", "买入", "担保品买入", "融资买入", "买券还券"}
SELL_OPS = {"证券卖出", "卖出", "担保品卖出", "卖券还款", "融券卖出"}


def is_bonus_or_split_op(op: str) -> bool:
    return any(k in op for k in ("红股", "送股", "转增", "配股上市", "股份转入", "除权"))


def is_dividend_op(op: str) -> bool:
    return ("红利" in op or "股息" in op) and "红股" not in op


def reconstruct_cycles(rows: list[dict]):
    trades_by_code = defaultdict(list)
    for r in rows:
        op = r.get("操作", "")
        if op in BUY_OPS or op in SELL_OPS or is_bonus_or_split_op(op):
            trades_by_code[r.get("证券代码", "")].append(r)

    init_qty_by_code: dict[str, int] = {}
    for code, trs in trades_by_code.items():
        cum = 0
        min_cum = 0
        for r in trs:
            op = r["操作"]
            q = abs(int(Decimal(r.get("成交数量") or "0")))
            cum += q if (op in BUY_OPS or is_bonus_or_split_op(op)) else -q
            min_cum = min(min_cum, cum)
        if min_cum < 0:
            init_qty_by_code[code] = -min_cum
        else:
            first_day = trs[0]["成交日期"]
            first_day_trs = [x for x in trs if x["成交日期"] == first_day]
            day_delta = sum(
                abs(int(Decimal(x.get("成交数量") or "0")))
                * (1 if (x["操作"] in BUY_OPS or is_bonus_or_split_op(x["操作"])) else -1)
                for x in first_day_trs
            )
            last_bal = int(Decimal(first_day_trs[-1].get("股票余额", "0") or "0"))
            # 仅当最早一段首日收盘余额大于首日净买入时判定为期初带入底仓
            if first_day == rows[0].get("成交日期") and last_bal > day_delta:
                init_qty_by_code[code] = last_bal - day_delta
            else:
                init_qty_by_code[code] = 0

    bal = defaultdict(int)
    active: dict[str, dict] = {}
    for c, q in init_qty_by_code.items():
        if q > 0:
            bal[c] = q
            active[c] = {
                "code": c,
                "name": trades_by_code[c][0].get("证券名称", ""),
                "carried_in": True,
                "init_qty": q,
                "buys": [],
                "sells": [],
                "div_cash": Decimal("0"),
                "events": [],
            }

    closed = []
    carried_closed = []
    last_sell_global = None

    for r in rows:
        op = r.get("操作", "")
        code = r.get("证券代码", "")
        name = r.get("证券名称", "")
        if is_dividend_op(op):
            if code in active:
                active[code]["div_cash"] += D(r.get("发生金额"))
            continue
        if is_bonus_or_split_op(op):
            q_bonus = abs(int(Decimal(r.get("成交数量") or "0")))
            if q_bonus > 0 and bal[code] > 0:
                bal[code] += q_bonus
            continue
        if op not in BUY_OPS and op not in SELL_OPS:
            continue

        is_buy = op in BUY_OPS
        qty = abs(int(Decimal(r["成交数量"])))
        price = D(r.get("成交均价"))
        amt = D(r.get("成交金额"))
        cash_delta = D(r.get("发生金额"))
        comm = D(r.get("手续费"))
        stamp = D(r.get("印花税"))
        other = D(r.get("其他杂费"))
        try:
            dt_obj, d_raw, t_raw = parse_dt_flex(r["成交日期"], r.get("成交时间") or "09:30:00")
        except ValueError:
            continue

        prev_b = bal[code]
        new_b = prev_b + (qty if is_buy else -qty)
        if new_b < 0:
            # 容错：若中途出现送转股未记录行，补齐差额并标注
            new_b = 0

        if code not in active:
            active[code] = {
                "code": code,
                "name": name,
                "carried_in": False,
                "init_qty": 0,
                "buys": [],
                "sells": [],
                "div_cash": Decimal("0"),
                "events": [],
            }

        ev = {
            "date": d_raw,
            "time": t_raw,
            "dt": dt_obj,
            "op": "证券买入" if is_buy else "证券卖出",
            "qty": qty,
            "price": price,
            "amt": amt,
            "cash_delta": cash_delta,
            "fee": comm + stamp + other,
            "comm": comm,
            "stamp": stamp,
            "contract": r.get("合同编号") or f"row-{r['_orig_idx']}",
            "bal_before": prev_b,
            "bal_after": new_b,
            "prev_global_sell": last_sell_global,
        }
        active[code]["name"] = name
        active[code]["events"].append(ev)
        if is_buy:
            active[code]["buys"].append(ev)
        else:
            active[code]["sells"].append(ev)
            last_sell_global = (dt_obj, d_raw, code, name)

        bal[code] = new_b
        if new_b == 0:
            fin = active.pop(code)
            if fin["carried_in"]:
                carried_closed.append(fin)
            else:
                closed.append(fin)

    open_end = [(c["code"], c["name"], bal[c["code"]]) for c in active.values()]
    return closed, carried_closed, open_end


def load_readonly_market_env(env_file: Path) -> dict[str, str] | None:
    if not env_file.is_file():
        return None
    env: dict[str, str] = {}
    for line in env_file.read_text(encoding="utf-8").splitlines():
        line = line.strip()
        if not line or line.startswith("#") or "=" not in line:
            continue
        k, v = line.split("=", 1)
        k = k.removeprefix("export ").strip()
        v = v.strip()
        if len(v) >= 2 and v[0] == v[-1] and v[0] in ("'", '"'):
            v = v[1:-1]
        env[k] = v
    host = env.get("EXTERNAL_DB_HOST")
    port = env.get("EXTERNAL_DB_PORT") or "5432"
    user = env.get("EXTERNAL_DB_USERNAME")
    pw = (env.get("EXTERNAL_DB_PASSWORD") or "").replace("$$", "$")
    db = env.get("EXTERNAL_DB_DATABASE") or "ifind_db"
    if not (host and user and pw):
        return None
    return {
        "PGHOST": host,
        "PGPORT": port,
        "PGUSER": user,
        "PGPASSWORD": pw,
        "PGDATABASE": db,
        "PGOPTIONS": "-c default_transaction_read_only=on -c statement_timeout=30000",
    }


def fetch_market_context(pg_env: dict[str, str], codes: list[str], min_date: str, max_date: str):
    def query_csv(sql: str) -> list[dict]:
        full = os.environ.copy()
        full.update(pg_env)
        res = subprocess.run(
            ["psql", "-v", "ON_ERROR_STOP=1", "-q", "--csv", "-c", sql],
            env=full,
            capture_output=True,
            text=True,
            check=True,
        )
        return list(csv.DictReader(io.StringIO(res.stdout)))

    # 往前多取 30 天用于计算前 5 日涨幅与交易日间隔
    d0 = datetime.strptime(min_date, "%Y-%m-%d")
    d1 = datetime.strptime(max_date, "%Y-%m-%d")
    start_str = f"{d0.year - 1 if d0.month <= 2 else d0.year:04d}-{11 if d0.month <= 2 else d0.month - 2:02d}-01"
    end_str = f"{d1.year + 1 if d1.month == 12 else d1.year:04d}-{1 if d1.month == 12 else d1.month + 1:02d}-28"

    td_rows = query_csv(
        f"SELECT days::text AS d FROM public.tradingdays "
        f"WHERE days >= '{start_str}' AND days <= '{end_str}' AND days = tradingdays ORDER BY days"
    )
    open_days = [r["d"] for r in td_rows]
    day_idx = {d: i for i, d in enumerate(open_days)}

    bars = defaultdict(dict)
    if codes:
        date_re = re.compile(r"^\d{4}-\d{2}-\d{2}$")
        ts_re = re.compile(r"^\d{6}\.(SH|SZ|BJ)$")
        if not (date_re.match(start_str) and date_re.match(end_str)):
            raise ValueError("invalid date boundary for SQL query")
        valid_ts = sorted({ts for c in codes if ts_re.match(ts := to_ts_code(c))})
        if valid_ts:
            codes_sql = ",".join(f"'{ts}'" for ts in valid_ts)
            bar_rows = query_csv(
                f"SELECT code, time::date::text AS d, "
                f"open::float8 AS open, high::float8 AS high, low::float8 AS low, close::float8 AS close, "
                f"coalesce(adj_factor, 1.0)::float8 AS adj_factor "
                f"FROM public.stock_daily "
                f"WHERE code IN ({codes_sql}) AND time >= '{start_str}' AND time <= '{end_str}' "
                f"ORDER BY code, time"
            )
        else:
            bar_rows = []
        for r in bar_rows:
            try:
                bars[r["code"]][r["d"]] = {
                    "open": float(r["open"]),
                    "high": float(r["high"]),
                    "low": float(r["low"]),
                    "close": float(r["close"]),
                    "adj": float(r["adj_factor"]) if r["adj_factor"] else 1.0,
                }
            except (ValueError, TypeError):
                pass
    return open_days, day_idx, bars


def summarize_group(label: str, items: list[dict]):
    if not items:
        print(f"  {label:28s} | n=  0")
        return
    n = len(items)
    wins = [x for x in items if x["net_pnl"] > 0]
    losses = [x for x in items if x["net_pnl"] <= 0]
    wr = len(wins) / n * 100.0
    net = sum(x["net_pnl"] for x in items)
    fees = sum(x["fees"] for x in items)
    avg_r = mean(x["ret"] for x in items) * 100.0
    aw = mean(x["ret"] for x in wins) * 100.0 if wins else 0.0
    al = mean(x["ret"] for x in losses) * 100.0 if losses else 0.0
    pl = (aw / abs(al)) if al < 0 else float("inf")
    sw = sum(x["net_pnl"] for x in wins)
    sl = abs(sum(x["net_pnl"] for x in losses))
    pf = sw / sl if sl > 0 else float("inf")
    t1c = [x["t1_close_ret"] for x in items if x["t1_close_ret"] is not None]
    t1_s = f"{mean(t1c)*100:+5.2f}%" if t1c else "  N/A "
    print(
        f"  {label:28s} | n={n:3d} | 胜率={wr:5.1f}% | 净利={net:+9.0f} | 费用={fees:6.0f} "
        f"| 均收益={avg_r:+6.2f}% | 盈亏比={pl:4.2f} | PF={pf:5.2f} | T+1收={t1_s}"
    )


def main():
    parser = argparse.ArgumentParser(description="DX 个人交易宪章 v1.0 交割单自动体检与晋级闸门审核")
    parser.add_argument("ledger", type=Path, help="券商交割单文件路径 (.xls / .tsv / .csv)")
    parser.add_argument("--since", type=str, default=None, help="仅体检首次买入日期 >= YYYY-MM-DD 的闭环交易")
    parser.add_argument("--until", type=str, default=None, help="仅体检首次买入日期 <= YYYY-MM-DD 的闭环交易")
    parser.add_argument("--stage", type=int, choices=[1, 2, 3], default=1, help="当前所处扩仓台阶 (1/2/3，默认 1)")
    parser.add_argument("--capital", type=float, default=None, help="可选：阶段初始总资金(元)，用于精确计算账户回撤%%与安全利润垫%%")
    parser.add_argument(
        "--env-file",
        type=Path,
        default=Path(__file__).resolve().parent.parent / ".env",
        help="只读行情库 .env 配置路径（默认仓库根目录 .env）",
    )
    parser.add_argument("--no-db", action="store_true", help="离线模式，不查询 ifind_db 行情库")
    parser.add_argument("--top-violations", type=int, default=15, help="展示最近/最重破戒明细条数（默认 15）")
    args = parser.parse_args()

    if not args.ledger.is_file():
        print(f"错误：找不到交割单文件 {args.ledger}", file=sys.stderr)
        sys.exit(1)

    rows = parse_rows(args.ledger)
    if not rows:
        print("交割单为空，无交易记录。")
        sys.exit(0)

    closed, carried_closed, open_end = reconstruct_cycles(rows)

    # 过滤时间窗口（在完整还原持仓之后再按首买日期过滤，保证库存连续性零误差）
    def fmt_d(d8: str) -> str:
        return f"{d8[:4]}-{d8[4:6]}-{d8[6:8]}"

    filtered_closed = []
    for c in closed:
        bdate = fmt_d(c["buys"][0]["date"])
        if args.since and bdate < args.since:
            continue
        if args.until and bdate > args.until:
            continue
        filtered_closed.append(c)

    if not filtered_closed:
        print(f"在筛选区间 [{args.since or '起'} .. {args.until or '止'}] 内暂无完整闭环交易。")
        if open_end:
            print("当前未平持仓：", open_end)
        sys.exit(0)

    # 尝试只读拉取行情上下文
    open_days, day_idx, bars = [], {}, {}
    db_connected = False
    if not args.no_db:
        pg_env = load_readonly_market_env(args.env_file)
        if pg_env:
            try:
                min_d = min(fmt_d(c["buys"][0]["date"]) for c in filtered_closed)
                max_d = max(fmt_d(c["sells"][-1]["date"]) for c in filtered_closed)
                open_days, day_idx, bars = fetch_market_context(
                    pg_env, [c["code"] for c in filtered_closed], min_d, max_d
                )
                db_connected = True
            except Exception as exc:
                print(f"[提示] 只读行情库连接失败（自动降级为离线审计）: {exc}", file=sys.stderr)

    # 逐笔计算绩效与宪章破戒审计
    audited = []
    min5_fee_orders = 0
    total_orders = 0
    small_5k_orders = 0

    for c in filtered_closed:
        code = c["code"]
        ts = to_ts_code(code)
        buy_amt = sum(e["amt"] for e in c["buys"])
        sell_amt = sum(e["amt"] for e in c["sells"])
        fees = sum(e["fee"] for e in c["events"])
        gross_pnl = float(sell_amt - buy_amt)
        net_pnl = float(sum(e["cash_delta"] for e in c["events"]) + c["div_cash"])

        running_cost, peak_cost = Decimal("0"), Decimal("0")
        for e in c["events"]:
            if e["op"] == "证券买入":
                running_cost += e["amt"]
                peak_cost = max(peak_cost, running_cost)
            elif e["bal_before"] > 0:
                running_cost *= Decimal(e["bal_after"]) / Decimal(e["bal_before"])

        # 合并同合同拆单
        buy_orders, seen_b = [], {}
        for e in c["buys"]:
            k = (e["date"], e["contract"])
            if k not in seen_b:
                seen_b[k] = {"date": e["date"], "time": e["time"], "dt": e["dt"], "qty": 0, "amt": Decimal("0"), "comm": Decimal("0")}
                buy_orders.append(seen_b[k])
            seen_b[k]["qty"] += e["qty"]
            seen_b[k]["amt"] += e["amt"]
            seen_b[k]["comm"] += e["comm"]
        for bo in buy_orders:
            bo["avg_price"] = float(bo["amt"] / Decimal(bo["qty"]))
            total_orders += 1
            if bo["comm"] == Decimal("5.000"):
                min5_fee_orders += 1
            if bo["amt"] < Decimal("5000"):
                small_5k_orders += 1

        sell_orders, seen_s = [], {}
        for e in c["sells"]:
            k = (e["date"], e["contract"])
            if k not in seen_s:
                seen_s[k] = {"date": e["date"], "time": e["time"], "dt": e["dt"], "qty": 0, "amt": Decimal("0"), "comm": Decimal("0")}
                sell_orders.append(seen_s[k])
            seen_s[k]["qty"] += e["qty"]
            seen_s[k]["amt"] += e["amt"]
            seen_s[k]["comm"] += e["comm"]
        for so in sell_orders:
            so["avg_price"] = float(so["amt"] / Decimal(so["qty"]))
            total_orders += 1
            if so["comm"] == Decimal("5.000"):
                min5_fee_orders += 1
            if so["amt"] < Decimal("5000"):
                small_5k_orders += 1

        fb, ls = buy_orders[0], sell_orders[-1]
        bdate, sdate = fmt_d(fb["date"]), fmt_d(ls["date"])
        cal_days = (datetime.strptime(sdate, "%Y-%m-%d") - datetime.strptime(bdate, "%Y-%m-%d")).days
        td_held = (day_idx[sdate] - day_idx[bdate]) if (bdate in day_idx and sdate in day_idx) else None

        # 建仓行为分类
        has_buy_after_sell = any(b["dt"] > sell_orders[0]["dt"] for b in buy_orders)
        distinct_bdates = {b["date"] for b in buy_orders}
        if len(buy_orders) == 1:
            scale_type = "单笔一次建仓"
        elif has_buy_after_sell:
            scale_type = "持仓做T"
        else:
            p0 = fb["avg_price"]
            later = [b["avg_price"] for b in buy_orders[1:]]
            if all(p < p0 * 0.995 for p in later):
                scale_type = "下跌补仓"
            elif all(p > p0 * 1.005 for p in later):
                scale_type = "顺势加仓"
            elif len(distinct_bdates) == 1:
                scale_type = "同日分批建仓"
            else:
                scale_type = "多日混合加仓"

        # 卖后急换/反手买回检测（含同股再买）
        prev_sell = c["buys"][0]["prev_global_sell"]
        quick_secs = None
        same_stock_quick = False
        if prev_sell and prev_sell[1] == fb["date"]:
            diff = (fb["dt"] - prev_sell[0]).total_seconds()
            if 0 <= diff <= 3600 * 6:
                quick_secs = diff
                same_stock_quick = prev_sell[2] == code

        # K 线买点与前 5 日涨幅还原
        buy_pct, ret_5d, t1_close_ret = None, None, None
        at_limit_buy = False
        entry_style = "离线未标定"
        sb = bars.get(ts, {})
        b_idx = day_idx.get(bdate)
        if b_idx is not None and bdate in sb and b_idx >= 1 and open_days[b_idx - 1] in sb:
            bar0 = sb[bdate]
            prev_bar = sb[open_days[b_idx - 1]]
            adj0 = bar0["adj"] if bar0["adj"] > 0 else 1.0
            adjp = prev_bar["adj"] if prev_bar["adj"] > 0 else 1.0
            pc = prev_bar["close"] * (adjp / adj0)
            p0 = fb["avg_price"]
            lim = limit_thresh(code, c["name"])
            if pc > 0:
                buy_pct = (p0 - pc) / pc
                lim_px = round(pc * (1.0 + lim), 2)
                at_limit_buy = p0 >= lim_px - 0.02 or buy_pct >= lim - 0.006
                if at_limit_buy:
                    entry_style = "打板确认"
                elif buy_pct >= (0.05 if lim == 0.20 else 0.03):
                    entry_style = "半路追高未封板"
                elif buy_pct >= -0.02:
                    entry_style = "平盘/低位起势"
                else:
                    entry_style = "水下抄底"
            if b_idx >= 6 and open_days[b_idx - 6] in sb:
                b6 = sb[open_days[b_idx - 6]]
                if b6["close"] > 0 and b6["adj"] > 0:
                    ret_5d = (prev_bar["close"] * adjp) / (b6["close"] * b6["adj"]) - 1.0
            if b_idx + 1 < len(open_days) and open_days[b_idx + 1] in sb:
                b1 = sb[open_days[b_idx + 1]]
                if p0 > 0 and b1["adj"] > 0:
                    t1_close_ret = (b1["close"] * (b1["adj"] / adj0) - p0) / p0

        ret = net_pnl / float(peak_cost) if peak_cost > 0 else 0.0

        # 宪章破戒审计（分 严重 / 中度 / 轻度）
        severe_flags: list[str] = []
        moderate_flags: list[str] = []
        minor_flags: list[str] = []

        if scale_type in ("下跌补仓", "多日混合加仓"):
            severe_flags.append(scale_type)
        if scale_type == "持仓做T":
            severe_flags.append("持仓反复做T")
        held_check = td_held if td_held is not None else cal_days
        if net_pnl < 0 and (td_held is not None and td_held > 2 or td_held is None and cal_days > 4):
            severe_flags.append(f"亏损扛单({held_check}{'T' if td_held is not None else 'd'})")
        if ret <= -0.10:
            severe_flags.append(f"击穿-10%熔断({ret*100:.1f}%)")
        elif ret <= -0.08:
            moderate_flags.append(f"触及-8%止损红线({ret*100:.1f}%)")
        if quick_secs is not None:
            act_lbl = "反手买回" if same_stock_quick else "换股"
            if quick_secs <= 300:
                severe_flags.append(f"卖后5分钟内急{act_lbl}({int(quick_secs)}秒)")
            elif quick_secs < 3600:
                severe_flags.append(f"违反60分冷静期·卖后{max(1, int(quick_secs//60))}分{act_lbl}")

        if "10:30:00" <= fb["time"] < "14:30:00":
            moderate_flags.append(f"垃圾时段({fb['time'][:5]})")
        elif fb["time"] >= "10:00:00" or fb["time"] < "09:30:00":
            moderate_flags.append(f"主买窗口外({fb['time'][:5]})")
        if any(b["amt"] < Decimal("5000") for b in buy_orders):
            severe_flags.append("<5千碎单")

        audited.append({
            "code": code,
            "name": c["name"],
            "board": board_label(code),
            "bdate": bdate,
            "btime": fb["time"],
            "sdate": sdate,
            "td_held": td_held,
            "cal_days": cal_days,
            "peak_cost": float(peak_cost),
            "gross_pnl": gross_pnl,
            "net_pnl": net_pnl,
            "fees": float(fees),
            "ret": ret,
            "scale_type": scale_type,
            "entry_style": entry_style,
            "buy_pct": buy_pct,
            "ret_5d": ret_5d,
            "t1_close_ret": t1_close_ret,
            "severe": severe_flags,
            "moderate": moderate_flags,
            "minor": minor_flags,
        })

    # 若未指定 --capital，使用阶段最大单笔投入 / 0.30（或历史参考资金）估算参考本金，并明确标注
    inferred_cap = args.capital
    cap_note = "用户指定本金"
    if inferred_cap is None:
        max_single = max(x["peak_cost"] for x in audited)
        inferred_cap = max(max_single / 0.30, 1.0)
        cap_note = f"按最大单笔投入({max_single:.0f}元)÷3成估算，建议传 --capital 精确核算"

    # 计算阶段累计净利曲线 & 峰值净值百分比回撤
    audited.sort(key=lambda x: (x["sdate"], x["bdate"], x["btime"]))
    cum = 0.0
    peak_equity = inferred_cap
    max_abs_dd = 0.0
    dd_pct = 0.0
    for x in audited:
        cum += x["net_pnl"]
        equity = inferred_cap + cum
        peak_equity = max(peak_equity, equity)
        max_abs_dd = min(max_abs_dd, equity - peak_equity)
        if peak_equity > 0:
            dd_pct = max(dd_pct, (peak_equity - equity) / peak_equity * 100.0)
    net_total = sum(x["net_pnl"] for x in audited)
    cushion_pct = net_total / inferred_cap * 100.0

    compliant = [x for x in audited if not x["severe"] and not x["moderate"]]
    clean_no_severe = [x for x in audited if not x["severe"]]
    violated_severe = [x for x in audited if x["severe"]]
    violated_any = [x for x in audited if x["severe"] or x["moderate"]]

    def calc_pf(sub: list[dict]) -> float:
        sw = sum(x["net_pnl"] for x in sub if x["net_pnl"] > 0)
        sl = abs(sum(x["net_pnl"] for x in sub if x["net_pnl"] <= 0))
        return sw / sl if sl > 0 else (float("inf") if sw > 0 else 0.0)

    comp_pf = calc_pf(compliant)
    severe_rate = len(violated_severe) / len(audited)

    rule = STAGE_RULES[args.stage]
    print("=" * 94)
    print(f"DX 个人交易宪章 v1.0 · 交割单体检报告 | {rule['name']}")
    print(
        f"区间: {min(x['bdate'] for x in audited)} ~ {max(x['sdate'] for x in audited)} | "
        f"闭环 {len(audited)} 笔 | 期初跨期 {len(carried_closed)} 笔 | 期末未平 {len(open_end)} 笔 | "
        f"行情核对: {'已连 ifind_db(只读)' if db_connected else '离线模式(--no-db)'}"
    )
    print("=" * 94)

    print("\n【一、扩仓晋级闸门体检】")
    checks = [
        (
            "闭环样本量",
            len(audited) >= rule["min_trades"],
            f"{len(audited)} / {rule['min_trades']} 笔",
        ),
        (
            "严重破戒率",
            severe_rate < rule["max_severe_rate"],
            f"{len(violated_severe)}/{len(audited)} ({severe_rate*100:.1f}%, 门槛 <{rule['max_severe_rate']*100:.0f}%)",
        ),
        (
            "合规单盈亏因子 PF",
            len(compliant) > 0 and comp_pf >= rule["min_pf"] and sum(x["net_pnl"] for x in compliant) > 0,
            f"PF={comp_pf:.2f}, 净利={sum(x['net_pnl'] for x in compliant):+.0f}元 (门槛 ≥{rule['min_pf']:.2f}且盈利)",
        ),
        (
            f"最大回撤 ({cap_note})",
            dd_pct < rule["max_dd_pct"],
            f"-{dd_pct:.1f}% ({max_abs_dd:+.0f}元 / 参考本金{inferred_cap:.0f}元, 红线 <{rule['max_dd_pct']:.0f}%)",
        ),
    ]
    if rule["min_profit_cushion_pct"] > 0:
        checks.append((
            "安全利润垫",
            cushion_pct >= rule["min_profit_cushion_pct"],
            f"{cushion_pct:+.1f}% (门槛 ≥+{rule['min_profit_cushion_pct']:.0f}%)",
        ))

    all_pass = True
    for name, ok, detail in checks:
        mark = "[PASS]" if ok else "[FAIL]"
        if not ok:
            all_pass = False
        print(f"  {mark} {name:26s}: {detail}")

    verdict = f"达成晋级条件 → 可升级至 {rule['next_stage']}" if all_pass else "暂未满足晋级门槛 → 继续留在当前档位打磨纪律"
    print(f"  >>> 综合判定: {verdict}")

    print("\n【二、合规交易 vs 破戒交易 对比】")
    summarize_group("全部闭环交易", audited)
    summarize_group("完全合规单(零严重+零中度)", compliant)
    summarize_group("无严重破戒单", clean_no_severe)
    summarize_group("触发严重破戒单", violated_severe)
    summarize_group("触发任意破戒(严重或中度)", violated_any)

    print("\n【三、破戒频次分布】")
    sev_cnt = Counter()
    mod_cnt = Counter()
    for x in audited:
        for f in x["severe"]:
            sev_cnt[f.split("(")[0]] += 1
        for f in x["moderate"]:
            mod_cnt[f.split("(")[0]] += 1
    if not sev_cnt and not mod_cnt:
        print("  零严重/中度破戒，纪律执行极佳！")
    else:
        for k, v in sev_cnt.most_common():
            print(f"  [严重] {k:20s}: {v:3d} 笔")
        for k, v in mod_cnt.most_common():
            print(f"  [中度] {k:20s}: {v:3d} 笔")
    if total_orders > 0:
        print(
            f"  [摩擦] 独立委托 {total_orders} 笔 · 触发5元最低佣金 {min5_fee_orders} 笔 "
            f"({min5_fee_orders/total_orders*100:.1f}%) · <5千元碎单 {small_5k_orders} 笔 ({small_5k_orders/total_orders*100:.1f}%)"
        )

    print("\n【四、板块 / 时段 / 买点拆解】")
    summarize_group("10cm 主板 (00/60)", [x for x in audited if "10cm" in x["board"]])
    summarize_group("20cm 创业/科创 (30/68)", [x for x in audited if "20cm" in x["board"]])
    summarize_group("09:30-10:00 早盘主窗口", [x for x in audited if "09:30:00" <= x["btime"] < "10:00:00"])
    summarize_group("10:00-10:30 早盘延展", [x for x in audited if "10:00:00" <= x["btime"] < "10:30:00"])
    summarize_group("10:30-14:30 盘中禁区", [x for x in audited if "10:30:00" <= x["btime"] < "14:30:00"])
    summarize_group("14:30-15:00 尾盘", [x for x in audited if x["btime"] >= "14:30:00"])
    if db_connected:
        for st in ("打板确认", "平盘/低位起势", "半路追高未封板", "水下抄底"):
            summarize_group(f"买点 · {st}", [x for x in audited if x["entry_style"] == st])

    if violated_any and args.top_violations > 0:
        print(f"\n【五、破戒单明细（按亏损额排序 Top {min(args.top_violations, len(violated_any))}）】")
        for x in sorted(violated_any, key=lambda z: z["net_pnl"])[: args.top_violations]:
            flags = " / ".join(x["severe"] + x["moderate"])
            held_s = f"{x['td_held']}T" if x["td_held"] is not None else f"{x['cal_days']}d"
            print(
                f"  {x['bdate']} {x['btime'][:5]}->{x['sdate']}({held_s:>4s}) | "
                f"{x['code']} {x['name']:8s} | 投入{x['peak_cost']:7.0f} | "
                f"净利{x['net_pnl']:+8.0f} ({x['ret']*100:+6.1f}%) | 破戒: {flags}"
            )

    if open_end:
        print("\n【当前未平仓位提醒】")
        for code, name, qty in open_end:
            print(f"  {code} {name}: {qty} 股（请按宪章核查破位线与最多2T亏损止损红线）")


if __name__ == "__main__":
    main()
