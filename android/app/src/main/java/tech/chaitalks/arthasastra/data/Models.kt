package tech.chaitalks.arthasastra.data

import org.json.JSONObject

// Amounts are integer cents with Plaid's sign: positive = money out.

data class ServerStatus(val setupRequired: Boolean, val version: String)

data class SignIn(val token: String, val username: String)

data class NetWorth(val total: Long, val assets: Long, val liabilities: Long) {
    companion object {
        fun from(o: JSONObject) = NetWorth(o.getLong("total_cents"), o.getLong("assets_cents"), o.getLong("liabilities_cents"))
    }
}

data class CategoryAmount(val id: Long, val name: String, val color: String, val cents: Long)

data class Paycheck(val date: String, val name: String, val cents: Long, val account: String)

data class Recurring(
    val name: String,
    val frequency: String,
    val typicalCents: Long,
    val monthlyCents: Long,
    val nextDate: String,
    val category: String,
)

data class Summary(
    val month: String,
    val monthLabel: String,
    val isCurrentMonth: Boolean,
    val spent: Long,
    val income: Long,
    val left: Long,
    val prevMonth: String,
    val prevSpent: Long,
    val categories: List<CategoryAmount>,
    val paychecks: List<Paycheck>,
    val nextPayDate: String?,
    val recurring: List<Recurring>,
    val recurringMonthly: Long,
    val netWorth: NetWorth,
    val lastSyncAt: String?,
    val nextSync: String,
    val needsRelogin: List<String>,
    /** Budgeted categories for this month; null from a server without budgets. */
    val budgets: Budgets?,
    /** Null from a server without charts. */
    val pace: Pace?,
) {
    companion object {
        fun from(o: JSONObject) = Summary(
            month = o.getString("month"),
            monthLabel = o.getString("month_label"),
            isCurrentMonth = o.getBoolean("is_current_month"),
            spent = o.getLong("spent_cents"),
            income = o.getLong("income_cents"),
            left = o.getLong("left_cents"),
            prevMonth = o.getString("prev_month"),
            prevSpent = o.getLong("prev_spent_cents"),
            categories = o.getJSONArray("categories").objects().map {
                CategoryAmount(it.getLong("id"), it.getString("name"), it.getString("color"), it.getLong("cents"))
            },
            paychecks = o.getJSONArray("paychecks").objects().map {
                Paycheck(it.getString("date"), it.getString("name"), it.getLong("cents"), it.getString("account"))
            },
            nextPayDate = o.str("next_pay_date"),
            recurring = o.getJSONArray("recurring").objects().map {
                Recurring(
                    it.getString("name"), it.getString("frequency"), it.getLong("typical_cents"),
                    it.getLong("monthly_cents"), it.getString("next_date"), it.getString("category"),
                )
            },
            recurringMonthly = o.getLong("recurring_monthly_cents"),
            netWorth = NetWorth.from(o.getJSONObject("net_worth")),
            lastSyncAt = o.str("last_sync_at"),
            nextSync = o.getString("next_sync"),
            needsRelogin = o.getJSONArray("needs_relogin").strings(),
            budgets = o.optJSONObject("budgets")?.let(Budgets::from),
            pace = o.optJSONObject("pace")?.let(Pace::from),
        )
    }
}

data class Category(val id: Long, val name: String, val kind: String, val color: String) {
    companion object {
        fun from(o: JSONObject) = Category(o.getLong("id"), o.getString("name"), o.getString("kind"), o.getString("color"))
    }
}

/** Same filters as the website's Activity page. Empty fields are not sent. */
data class TxnFilter(
    val q: String = "",
    val accountId: Long? = null,
    val accountLabel: String? = null,
    val categoryId: Long? = null,
    val categoryLabel: String? = null,
    val from: String? = null,
    val to: String? = null,
) {
    fun query(): List<Pair<String, String>> = buildList {
        if (q.isNotBlank()) add("q" to q.trim())
        accountId?.let { add("account" to it.toString()) }
        categoryId?.let { add("category" to it.toString()) }
        from?.let { add("from" to it) }
        to?.let { add("to" to it) }
    }

    val hasScope: Boolean get() = accountId != null || categoryId != null || from != null || to != null
}

data class Txn(
    val id: Long,
    val date: String,
    val name: String,
    val categoryId: Long,
    val category: String,
    val color: String,
    val kind: String,
    val accountId: Long,
    val account: String,
    val note: String?,
    val amount: Long,
    val pending: Boolean,
    val hidden: Boolean,
    /** Your share of a bill split with friends. */
    val myShare: Long?,
) {
    companion object {
        fun from(o: JSONObject) = Txn(
            id = o.getLong("id"),
            date = o.getString("date"),
            name = o.getString("name"),
            categoryId = o.getLong("category_id"),
            category = o.getString("category"),
            color = o.getString("color"),
            kind = o.getString("kind"),
            accountId = o.getLong("account_id"),
            account = o.getString("account"),
            note = o.str("note"),
            amount = o.getLong("amount_cents"),
            pending = o.getBoolean("pending"),
            hidden = o.getBoolean("hidden"),
            myShare = if (o.has("my_share_cents")) o.long("my_share_cents") else null,
        )
    }
}

data class TxnPage(val total: Long, val page: Int, val hasMore: Boolean, val items: List<Txn>) {
    companion object {
        fun from(o: JSONObject) = TxnPage(
            o.getLong("total"), o.getInt("page"), o.getBoolean("has_more"),
            o.getJSONArray("items").objects().map(Txn::from),
        )
    }
}

data class TxnDetail(
    val id: Long,
    val date: String,
    val name: String,
    val merchant: String?,
    val ruleLabel: String,
    val amount: Long,
    val pending: Boolean,
    val accountId: Long,
    val account: String,
    val plaidCategory: String?,
    val categoryId: Long,
    val category: String,
    val color: String,
    val categorySource: String,
    val note: String?,
    val hidden: Boolean,
    val hasRule: Boolean,
    /** Set when the bill was split with friends. */
    val split: TxnSplit?,
) {
    companion object {
        fun from(o: JSONObject) = TxnDetail(
            id = o.getLong("id"),
            date = o.getString("date"),
            name = o.getString("name"),
            merchant = o.str("merchant"),
            ruleLabel = o.getString("rule_label"),
            amount = o.getLong("amount_cents"),
            pending = o.getBoolean("pending"),
            accountId = o.getLong("account_id"),
            account = o.getString("account"),
            plaidCategory = o.str("plaid_category"),
            categoryId = o.getLong("category_id"),
            category = o.getString("category"),
            color = o.getString("color"),
            categorySource = o.getString("category_source"),
            note = o.str("note"),
            hidden = o.getBoolean("hidden"),
            hasRule = o.getBoolean("has_rule"),
            split = TxnSplit.from(o.optJSONObject("split")),
        )
    }
}

data class Account(
    val id: Long,
    val name: String,
    val label: String,
    val institution: String,
    val type: String,
    val typeLabel: String,
    val balance: Long?,
    val liability: Boolean,
    val isManual: Boolean,
    val hidden: Boolean,
    val needsRelogin: Boolean,
    val balanceUpdatedAt: String?,
) {
    companion object {
        fun from(o: JSONObject) = Account(
            id = o.getLong("id"),
            name = o.getString("name"),
            label = o.getString("label"),
            institution = o.getString("institution"),
            type = o.getString("type"),
            typeLabel = o.getString("type_label"),
            balance = o.long("balance_cents"),
            liability = o.getBoolean("liability"),
            isManual = o.getBoolean("is_manual"),
            hidden = o.getBoolean("hidden"),
            needsRelogin = o.getBoolean("needs_relogin"),
            balanceUpdatedAt = o.str("balance_updated_at"),
        )
    }
}

data class AccountsData(val netWorth: NetWorth, val accounts: List<Account>) {
    companion object {
        fun from(o: JSONObject) = AccountsData(
            NetWorth.from(o.getJSONObject("net_worth")),
            o.getJSONArray("accounts").objects().map(Account::from),
        )
    }
}

data class MiniTxn(
    val id: Long,
    val date: String,
    val name: String,
    val category: String,
    val color: String,
    val amount: Long,
    val pending: Boolean,
) {
    companion object {
        fun from(o: JSONObject) = MiniTxn(
            o.getLong("id"), o.getString("date"), o.getString("name"), o.getString("category"),
            o.getString("color"), o.getLong("amount_cents"), o.getBoolean("pending"),
        )
    }
}

data class AccountDetail(val account: Account, val monthIn: Long, val monthOut: Long, val recent: List<MiniTxn>) {
    companion object {
        fun from(o: JSONObject) = AccountDetail(
            Account.from(o), o.getLong("month_in_cents"), o.getLong("month_out_cents"),
            o.getJSONArray("recent").objects().map(MiniTxn::from),
        )
    }
}

data class DigestSummary(val id: Long, val createdAt: String, val count: Long, val outCents: Long, val inCents: Long, val pushed: Boolean)

data class DigestList(val digests: List<DigestSummary>, val nextSync: String) {
    companion object {
        fun from(o: JSONObject) = DigestList(
            o.getJSONArray("digests").objects().map {
                DigestSummary(
                    it.getLong("id"), it.getString("created_at"), it.getLong("count"),
                    it.getLong("out_cents"), it.getLong("in_cents"), it.getBoolean("pushed"),
                )
            },
            o.getString("next_sync"),
        )
    }
}

data class DigestItem(
    val transactionId: Long?,
    val date: String,
    val name: String,
    val amount: Long,
    val pending: Boolean,
    val category: String,
    val color: String,
)

data class DigestGroup(val account: String, val spent: Long, val items: List<DigestItem>)

data class DigestDetail(
    val id: Long,
    val createdAt: String,
    val count: Long,
    val outCents: Long,
    val inCents: Long,
    val pushError: String?,
    val groups: List<DigestGroup>,
) {
    companion object {
        fun from(o: JSONObject) = DigestDetail(
            id = o.getLong("id"),
            createdAt = o.getString("created_at"),
            count = o.getLong("count"),
            outCents = o.getLong("out_cents"),
            inCents = o.getLong("in_cents"),
            pushError = o.str("push_error"),
            groups = o.getJSONArray("groups").objects().map { g ->
                DigestGroup(
                    g.getString("account"),
                    g.getLong("spent_cents"),
                    g.getJSONArray("items").objects().map {
                        DigestItem(
                            it.long("transaction_id"), it.getString("date"), it.getString("name"),
                            it.getLong("amount_cents"), it.getBoolean("pending"), it.getString("category"), it.getString("color"),
                        )
                    },
                )
            },
        )
    }
}

data class Rule(val id: Long, val merchant: String, val category: String, val color: String) {
    companion object {
        fun from(o: JSONObject) = Rule(o.getLong("id"), o.getString("merchant"), o.getString("category"), o.getString("color"))
    }
}

data class SyncResult(val ok: Boolean, val added: Int, val modified: Int, val newTransactions: Int, val errors: List<String>) {
    companion object {
        fun from(o: JSONObject) = SyncResult(
            o.getBoolean("ok"), o.getInt("added"), o.getInt("modified"), o.getInt("new_transactions"),
            o.getJSONArray("errors").strings(),
        )
    }

    val message: String
        get() = when {
            errors.isNotEmpty() -> "Sync finished with problems: ${errors.joinToString("; ")}"
            newTransactions > 0 -> "Sync finished. $newTransactions new ${if (newTransactions == 1) "transaction" else "transactions"}."
            else -> "Sync finished. $added added, $modified updated."
        }
}

data class WidgetData(
    val monthLabel: String,
    val netWorth: Long,
    val spent: Long,
    val income: Long,
    val left: Long,
    val recent: List<MiniTxn>,
    val budgets: Budgets?,
    /** Null from a server without charts. */
    val trends: Trends?,
    val asOf: String,
) {
    companion object {
        fun from(o: JSONObject) = WidgetData(
            monthLabel = o.getString("month_label"),
            netWorth = o.getLong("net_worth_cents"),
            spent = o.getLong("spent_cents"),
            income = o.getLong("income_cents"),
            left = o.getLong("left_cents"),
            recent = o.getJSONArray("recent").objects().map(MiniTxn::from),
            budgets = o.optJSONObject("budgets")?.let(Budgets::from),
            trends = o.optJSONObject("trends")?.let(Trends::from),
            asOf = o.getString("as_of"),
        )
    }
}

/**
 * One category's budget for a month. `status` is "ok", "ahead" (spending
 * faster than the month allows), "over", or "none" (no limit set).
 */
data class BudgetLine(
    val categoryId: Long,
    val name: String,
    val color: String,
    val limit: Long?,
    val rollover: Boolean,
    val carry: Long,
    val available: Long,
    val spent: Long,
    val left: Long,
    val pace: Long?,
    val perDay: Long?,
    val average: Long,
    val usedPct: Int,
    val pacePct: Int?,
    val status: String,
) {
    val budgeted: Boolean get() = limit != null

    companion object {
        fun from(o: JSONObject) = BudgetLine(
            categoryId = o.getLong("category_id"),
            name = o.getString("name"),
            color = o.getString("color"),
            limit = o.long("limit_cents"),
            rollover = o.getBoolean("rollover"),
            carry = o.getLong("carry_cents"),
            available = o.getLong("available_cents"),
            spent = o.getLong("spent_cents"),
            left = o.getLong("left_cents"),
            pace = o.long("pace_cents"),
            perDay = o.long("per_day_cents"),
            average = o.getLong("average_cents"),
            usedPct = o.getInt("used_pct"),
            pacePct = if (o.isNull("pace_pct")) null else o.optInt("pace_pct"),
            status = o.getString("status"),
        )
    }
}

data class Budgets(
    val month: String,
    val monthLabel: String,
    val isCurrentMonth: Boolean,
    val daysLeft: Int,
    val any: Boolean,
    val totalAvailable: Long,
    val totalSpent: Long,
    val totalLeft: Long,
    val totalPace: Long?,
    val totalStatus: String,
    val unbudgeted: Long,
    val items: List<BudgetLine>,
    /** The JSON this came from, so widgets can cache it as is. */
    val json: String,
) {
    val totalPct: Int get() = if (totalAvailable > 0) (totalSpent.coerceAtLeast(0) * 100 / totalAvailable).toInt().coerceIn(0, 100) else 0
    val totalPacePct: Int? get() = totalPace?.takeIf { totalAvailable > 0 }?.let { (it * 100 / totalAvailable).toInt().coerceIn(0, 100) }

    companion object {
        fun from(o: JSONObject): Budgets {
            val t = o.getJSONObject("total")
            return Budgets(
                month = o.getString("month"),
                monthLabel = o.getString("month_label"),
                isCurrentMonth = o.getBoolean("is_current_month"),
                daysLeft = o.getInt("days_left"),
                any = o.getBoolean("any"),
                totalAvailable = t.getLong("available_cents"),
                totalSpent = t.getLong("spent_cents"),
                totalLeft = t.getLong("left_cents"),
                totalPace = t.long("pace_cents"),
                totalStatus = t.getString("status"),
                unbudgeted = o.getLong("unbudgeted_cents"),
                items = o.getJSONArray("items").objects().map(BudgetLine::from),
                json = o.toString(),
            )
        }
    }
}
