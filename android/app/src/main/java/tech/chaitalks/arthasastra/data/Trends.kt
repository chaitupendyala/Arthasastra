package tech.chaitalks.arthasastra.data

import org.json.JSONArray
import org.json.JSONObject

/** Running spending total by day of the month, against the month before. */
data class Pace(
    val label: String,
    val prevLabel: String,
    val current: List<Long>,
    val previous: List<Long>,
    val diff: Long,
    /** False when the month before has nothing to compare with. */
    val comparable: Boolean,
) {
    val any: Boolean get() = comparable || current.any { it != 0L }

    companion object {
        fun from(o: JSONObject) = Pace(
            o.getString("label"), o.getString("prev_label"),
            o.getJSONArray("this_cents").longs(), o.getJSONArray("prev_cents").longs(),
            o.getLong("diff_cents"), o.getBoolean("comparable"),
        )
    }
}

data class MonthFlow(val month: String, val label: String, val income: Long, val spent: Long)

/** A category this month so far, against its three-month average by the same day. */
data class CategoryChange(val id: Long, val name: String, val spent: Long, val usual: Long, val diff: Long)

data class NetWorthPoint(val date: String, val cents: Long)

/** Everything the charts draw (`/api/v1/trends`). */
data class Trends(
    val pace: Pace,
    val months: List<MonthFlow>,
    val keptPerMonth: Long?,
    val categories: List<CategoryChange>,
    val netWorth: List<NetWorthPoint>,
    /** The response as received, so widgets can cache it. */
    val json: String,
) {
    companion object {
        fun from(o: JSONObject) = Trends(
            pace = Pace.from(o.getJSONObject("pace")),
            months = o.getJSONArray("months").objects().map {
                MonthFlow(it.getString("month"), it.getString("label"), it.getLong("income_cents"), it.getLong("spent_cents"))
            },
            keptPerMonth = if (o.isNull("kept_per_month_cents")) null else o.getLong("kept_per_month_cents"),
            categories = o.getJSONArray("categories").objects().map {
                CategoryChange(it.getLong("id"), it.getString("name"), it.getLong("spent_cents"), it.getLong("usual_cents"), it.getLong("diff_cents"))
            },
            netWorth = o.getJSONArray("net_worth").objects().map { NetWorthPoint(it.getString("date"), it.getLong("cents")) },
            json = o.toString(),
        )
    }
}

private fun JSONArray.longs(): List<Long> = (0 until length()).map { getLong(it) }
