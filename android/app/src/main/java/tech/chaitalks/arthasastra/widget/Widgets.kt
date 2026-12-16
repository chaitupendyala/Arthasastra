package tech.chaitalks.arthasastra.widget

import android.app.PendingIntent
import android.appwidget.AppWidgetManager
import android.appwidget.AppWidgetProvider
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.view.View
import android.widget.RemoteViews
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.launch
import org.json.JSONObject
import tech.chaitalks.arthasastra.R
import tech.chaitalks.arthasastra.data.Api
import tech.chaitalks.arthasastra.data.Dates
import tech.chaitalks.arthasastra.data.Money
import tech.chaitalks.arthasastra.data.Session
import tech.chaitalks.arthasastra.data.WidgetData
import tech.chaitalks.arthasastra.data.parseColor
import tech.chaitalks.arthasastra.ui.MainActivity

/** Net worth plus this month's spent / income / left. */
class SnapshotWidget : AppWidgetProvider() {
    override fun onUpdate(context: Context, manager: AppWidgetManager, ids: IntArray) {
        Widgets.update(context, goAsync())
    }
}

/** The latest few transactions. */
class RecentWidget : AppWidgetProvider() {
    override fun onUpdate(context: Context, manager: AppWidgetManager, ids: IntArray) {
        Widgets.update(context, goAsync())
    }
}

/**
 * Fetches `/api/v1/widget` and redraws every placed widget. The last good
 * response is cached, so a widget keeps showing numbers while the phone is
 * off Tailscale; it just says when they're from.
 */
object Widgets {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private const val PREFS = "widgets"
    private const val KEY_CACHE = "last"

    /** Refresh from anywhere (the app calls this after changes). */
    fun refresh(context: Context) = update(context.applicationContext, null)

    fun update(context: Context, pending: android.content.BroadcastReceiver.PendingResult?) {
        val app = context.applicationContext
        val manager = AppWidgetManager.getInstance(app)
        val snapIds = manager.getAppWidgetIds(ComponentName(app, SnapshotWidget::class.java))
        val recentIds = manager.getAppWidgetIds(ComponentName(app, RecentWidget::class.java))
        if (snapIds.isEmpty() && recentIds.isEmpty()) {
            pending?.finish()
            return
        }
        scope.launch {
            try {
                val session = Session(app)
                val prefs = app.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
                var status: String? = null
                val data: WidgetData? = if (!session.signedIn) {
                    status = "Open the app to sign in"
                    null
                } else {
                    try {
                        val fresh = Api(session).widget()
                        prefs.edit().putString(KEY_CACHE, toJson(fresh)).apply()
                        fresh
                    } catch (e: Exception) {
                        status = "Offline"
                        prefs.getString(KEY_CACHE, null)?.let { runCatching { WidgetData.from(JSONObject(it)) }.getOrNull() }
                    }
                }
                snapIds.forEach { manager.updateAppWidget(it, snapshotViews(app, data, status)) }
                recentIds.forEach { manager.updateAppWidget(it, recentViews(app, data, status)) }
            } finally {
                pending?.finish()
            }
        }
    }

    private fun openApp(context: Context, path: String? = null): PendingIntent {
        val intent = Intent(context, MainActivity::class.java).apply {
            flags = Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP
            if (path != null) data = Uri.parse("arthasastra://open$path")
        }
        return PendingIntent.getActivity(
            context, path?.hashCode() ?: 0, intent,
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )
    }

    private fun footer(data: WidgetData?, status: String?): String = when {
        data == null -> status ?: "Loading…"
        status != null -> "$status · as of ${Dates.clock(data.asOf)}"
        else -> "Updated ${Dates.clock(data.asOf)}"
    }

    private fun snapshotViews(context: Context, data: WidgetData?, status: String?): RemoteViews {
        val v = RemoteViews(context.packageName, R.layout.widget_snapshot)
        v.setOnClickPendingIntent(R.id.widget_root, openApp(context))
        if (data == null) {
            v.setTextViewText(R.id.net_worth, "—")
            v.setTextViewText(R.id.spent, "—")
            v.setTextViewText(R.id.income, "—")
            v.setTextViewText(R.id.left, "—")
        } else {
            v.setTextViewText(R.id.net_worth, Money.whole(data.netWorth))
            v.setTextViewText(R.id.month_label, "${data.monthLabel} so far")
            v.setTextViewText(R.id.spent, Money.whole(data.spent))
            v.setTextViewText(R.id.income, Money.whole(data.income))
            v.setTextViewText(R.id.left, Money.whole(data.left))
            v.setTextColor(R.id.left, if (data.left < 0) NEG else TEXT)
        }
        v.setTextViewText(R.id.footer, footer(data, status))
        return v
    }

    private val ROWS = listOf(
        intArrayOf(R.id.row1, R.id.row1_dot, R.id.row1_name, R.id.row1_amount),
        intArrayOf(R.id.row2, R.id.row2_dot, R.id.row2_name, R.id.row2_amount),
        intArrayOf(R.id.row3, R.id.row3_dot, R.id.row3_name, R.id.row3_amount),
        intArrayOf(R.id.row4, R.id.row4_dot, R.id.row4_name, R.id.row4_amount),
        intArrayOf(R.id.row5, R.id.row5_dot, R.id.row5_name, R.id.row5_amount),
    )

    private fun recentViews(context: Context, data: WidgetData?, status: String?): RemoteViews {
        val v = RemoteViews(context.packageName, R.layout.widget_recent)
        v.setOnClickPendingIntent(R.id.widget_root, openApp(context, "/transactions"))
        val recent = data?.recent.orEmpty()
        ROWS.forEachIndexed { i, (row, dot, name, amount) ->
            val t = recent.getOrNull(i)
            if (t == null) {
                v.setViewVisibility(row, View.GONE)
            } else {
                v.setViewVisibility(row, View.VISIBLE)
                v.setTextColor(dot, parseColor(t.color))
                v.setTextViewText(name, if (t.pending) "${t.name} · pending" else t.name)
                val (text, isIn) = Money.signed(t.amount)
                v.setTextViewText(amount, text)
                v.setTextColor(amount, if (isIn) POS else TEXT)
                v.setOnClickPendingIntent(row, openApp(context, "/transactions/${t.id}"))
            }
        }
        v.setViewVisibility(R.id.empty, if (data != null && recent.isEmpty()) View.VISIBLE else View.GONE)
        v.setTextViewText(R.id.footer, footer(data, status))
        return v
    }

    private val TEXT = 0xFFFFFFFF.toInt()
    private val POS = 0xFF00BA7C.toInt()
    private val NEG = 0xFFF4212E.toInt()

    private fun toJson(d: WidgetData): String = JSONObject()
        .put("month_label", d.monthLabel)
        .put("net_worth_cents", d.netWorth)
        .put("spent_cents", d.spent)
        .put("income_cents", d.income)
        .put("left_cents", d.left)
        .put("as_of", d.asOf)
        .put("recent", org.json.JSONArray(d.recent.map {
            JSONObject().put("id", it.id).put("date", it.date).put("name", it.name).put("category", it.category)
                .put("color", it.color).put("amount_cents", it.amount).put("pending", it.pending)
        }))
        .toString()
}
