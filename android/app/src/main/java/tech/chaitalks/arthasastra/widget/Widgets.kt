package tech.chaitalks.arthasastra.widget

import android.app.PendingIntent
import android.appwidget.AppWidgetManager
import android.appwidget.AppWidgetProvider
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.res.ColorStateList
import android.graphics.Bitmap
import android.graphics.Canvas
import android.os.Build
import android.net.Uri
import android.view.View
import android.widget.RemoteViews
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.launch
import org.json.JSONObject
import tech.chaitalks.arthasastra.R
import tech.chaitalks.arthasastra.chart.ChartColors
import tech.chaitalks.arthasastra.chart.ChartKind
import tech.chaitalks.arthasastra.chart.ChartPainter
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

/** What's left in each budget this month, most used first. */
class BudgetWidget : AppWidgetProvider() {
    override fun onUpdate(context: Context, manager: AppWidgetManager, ids: IntArray) {
        Widgets.update(context, goAsync())
    }

    /** Resizing changes how many budgets fit. */
    override fun onAppWidgetOptionsChanged(context: Context, manager: AppWidgetManager, id: Int, options: android.os.Bundle) {
        Widgets.update(context, goAsync())
    }
}

/** One chart from the Trends screen. Each chart is its own widget. */
abstract class ChartWidget : AppWidgetProvider() {
    override fun onUpdate(context: Context, manager: AppWidgetManager, ids: IntArray) {
        Widgets.update(context, goAsync())
    }

    /** The chart is redrawn to fit the new size. */
    override fun onAppWidgetOptionsChanged(context: Context, manager: AppWidgetManager, id: Int, options: android.os.Bundle) {
        Widgets.update(context, goAsync())
    }
}

class PaceWidget : ChartWidget()

class MonthsWidget : ChartWidget()

class CategoriesWidget : ChartWidget()

class NetWorthWidget : ChartWidget()

/**
 * Fetches `/api/v1/widget` and redraws every placed widget. The last good
 * response is cached, so a widget keeps showing numbers while the phone is
 * off Tailscale; it just says when they're from.
 */
object Widgets {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private const val PREFS = "widgets"
    private const val KEY_CACHE = "last"

    private val CHARTS = listOf(
        ChartKind.PACE to PaceWidget::class.java,
        ChartKind.MONTHS to MonthsWidget::class.java,
        ChartKind.CATEGORIES to CategoriesWidget::class.java,
        ChartKind.NET_WORTH to NetWorthWidget::class.java,
    )

    /** Refresh from anywhere (the app calls this after changes). */
    fun refresh(context: Context) = update(context.applicationContext, null)

    fun update(context: Context, pending: android.content.BroadcastReceiver.PendingResult?) {
        val app = context.applicationContext
        val manager = AppWidgetManager.getInstance(app)
        val snapIds = manager.getAppWidgetIds(ComponentName(app, SnapshotWidget::class.java))
        val recentIds = manager.getAppWidgetIds(ComponentName(app, RecentWidget::class.java))
        val budgetIds = manager.getAppWidgetIds(ComponentName(app, BudgetWidget::class.java))
        val chartIds = CHARTS.flatMap { (kind, cls) -> manager.getAppWidgetIds(ComponentName(app, cls)).map { kind to it } }
        if (snapIds.isEmpty() && recentIds.isEmpty() && budgetIds.isEmpty() && chartIds.isEmpty()) {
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
                snapIds.forEach { manager.updateAppWidget(it, snapshotViews(app, data, status, session.hideAmounts)) }
                recentIds.forEach { manager.updateAppWidget(it, recentViews(app, data, status)) }
                budgetIds.forEach { id ->
                    val rows = budgetRowsFor(manager.getAppWidgetOptions(id))
                    manager.updateAppWidget(id, budgetViews(app, data, status, rows, session.hideAmounts))
                }
                chartIds.forEach { (kind, id) ->
                    manager.updateAppWidget(id, chartViews(app, kind, data, status, manager.getAppWidgetOptions(id), session.hideAmounts))
                }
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

    private fun shown(amount: String, hide: Boolean) = if (hide) Money.HIDDEN else amount

    private fun snapshotViews(context: Context, data: WidgetData?, status: String?, hide: Boolean): RemoteViews {
        val v = RemoteViews(context.packageName, R.layout.widget_snapshot)
        v.setOnClickPendingIntent(R.id.widget_root, openApp(context))
        if (data == null) {
            v.setTextViewText(R.id.net_worth, "—")
            v.setTextViewText(R.id.spent, "—")
            v.setTextViewText(R.id.income, "—")
            v.setTextViewText(R.id.left, "—")
        } else {
            v.setTextViewText(R.id.net_worth, shown(Money.whole(data.netWorth), hide))
            v.setTextViewText(R.id.month_label, "${data.monthLabel} so far")
            v.setTextViewText(R.id.spent, shown(Money.whole(data.spent), hide))
            v.setTextViewText(R.id.income, shown(Money.whole(data.income), hide))
            v.setTextViewText(R.id.left, shown(Money.whole(data.left), hide))
            v.setTextColor(R.id.left, if (data.left < 0 && !hide) NEG else TEXT)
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

    private val BUDGET_ROWS = listOf(
        intArrayOf(R.id.brow1, R.id.brow1_dot, R.id.brow1_name, R.id.brow1_left, R.id.brow1_bar),
        intArrayOf(R.id.brow2, R.id.brow2_dot, R.id.brow2_name, R.id.brow2_left, R.id.brow2_bar),
        intArrayOf(R.id.brow3, R.id.brow3_dot, R.id.brow3_name, R.id.brow3_left, R.id.brow3_bar),
        intArrayOf(R.id.brow4, R.id.brow4_dot, R.id.brow4_name, R.id.brow4_left, R.id.brow4_bar),
        intArrayOf(R.id.brow5, R.id.brow5_dot, R.id.brow5_name, R.id.brow5_left, R.id.brow5_bar),
        intArrayOf(R.id.brow6, R.id.brow6_dot, R.id.brow6_name, R.id.brow6_left, R.id.brow6_bar),
    )

    /** How many budget rows fit the widget's current height (portrait). */
    private fun budgetRowsFor(options: android.os.Bundle?): Int {
        val h = options?.getInt(AppWidgetManager.OPTION_APPWIDGET_MAX_HEIGHT, 0) ?: 0
        if (h <= 0) return BUDGET_ROWS.size
        return ((h - 84) / 36).coerceIn(1, BUDGET_ROWS.size)
    }

    private fun statusColor(status: String): Int = when (status) {
        "over" -> NEG
        "ahead" -> WARN
        else -> POS
    }

    private fun budgetViews(context: Context, data: WidgetData?, status: String?, maxRows: Int, hide: Boolean): RemoteViews {
        val v = RemoteViews(context.packageName, R.layout.widget_budgets)
        v.setOnClickPendingIntent(R.id.widget_root, openApp(context, "/budgets"))
        val b = data?.budgets
        val items = b?.items.orEmpty()
        if (b == null || !b.any) {
            v.setTextViewText(R.id.total_left, "")
            v.setTextViewText(R.id.subtitle, data?.monthLabel?.let { "$it so far" } ?: "This month")
        } else {
            v.setTextViewText(R.id.total_left, shown(Money.leftOrOver(b.totalLeft), hide))
            v.setTextColor(R.id.total_left, if (b.totalLeft < 0) NEG else TEXT)
            val days = if (b.daysLeft > 0) " · ${b.daysLeft} ${if (b.daysLeft == 1) "day" else "days"} left" else ""
            v.setTextViewText(R.id.subtitle, shown("${Money.whole(b.totalSpent)} of ${Money.whole(b.totalAvailable)}", hide) + days)
        }
        BUDGET_ROWS.forEachIndexed { i, (row, dot, name, left, bar) ->
            val line = items.getOrNull(i)
            if (line == null || i >= maxRows) {
                v.setViewVisibility(row, View.GONE)
            } else {
                v.setViewVisibility(row, View.VISIBLE)
                v.setTextColor(dot, parseColor(line.color))
                v.setTextViewText(name, line.name)
                v.setTextViewText(left, shown(Money.leftOrOver(line.left), hide))
                v.setTextColor(left, when (line.status) { "over" -> NEG; "ahead" -> WARN; else -> TEXT })
                v.setProgressBar(bar, 100, line.usedPct.coerceIn(0, 100), false)
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
                    v.setColorStateList(bar, "setProgressTintList", ColorStateList.valueOf(statusColor(line.status)))
                }
            }
        }
        v.setViewVisibility(R.id.empty, if (data != null && (b == null || !b.any)) View.VISIBLE else View.GONE)
        v.setTextViewText(R.id.footer, footer(data, status))
        return v
    }

    /** Draws [kind] as a picture sized to the widget. */
    fun chartViews(context: Context, kind: ChartKind, data: WidgetData?, status: String?, options: android.os.Bundle?, hide: Boolean): RemoteViews {
        val v = RemoteViews(context.packageName, R.layout.widget_chart)
        v.setOnClickPendingIntent(R.id.widget_root, openApp(context, "/trends"))
        v.setTextViewText(R.id.chart_title, kind.title)
        val t = data?.trends
        val drawable = t != null && kind.hasData(t)
        v.setTextViewText(R.id.chart_headline, t?.let { kind.headline(it, hide) }.orEmpty())
        v.setTextViewText(
            R.id.chart_note,
            when {
                data == null -> status ?: "Loading…"
                t == null -> "Update your server to see charts."
                !drawable -> kind.empty
                else -> kind.note(t, hide)
            },
        )
        val height = (options?.getInt(AppWidgetManager.OPTION_APPWIDGET_MAX_HEIGHT, 0) ?: 0).takeIf { it > 0 } ?: 180
        val width = (options?.getInt(AppWidgetManager.OPTION_APPWIDGET_MIN_WIDTH, 0) ?: 0).takeIf { it > 0 } ?: 280
        // Short widgets give the footer's space to the chart, unless it has news.
        val footer = data != null && (status != null || height >= 170)
        v.setViewVisibility(R.id.footer, if (footer) View.VISIBLE else View.GONE)
        v.setTextViewText(R.id.footer, footer(data, status))
        v.setViewVisibility(R.id.chart_image, if (drawable) View.VISIBLE else View.INVISIBLE)
        if (t != null && drawable) {
            val d = context.resources.displayMetrics.density.coerceAtMost(3f)
            val w = ((width - 28).coerceIn(120, 480) * d).toInt()
            val h = ((height - 28 - 48 - if (footer) 20 else 0).coerceIn(50, 360) * d).toInt()
            val bitmap = Bitmap.createBitmap(w, h, Bitmap.Config.ARGB_8888)
            ChartPainter(Canvas(bitmap), w.toFloat(), h.toFloat(), d, CHART_COLORS, hide).draw(kind, t)
            v.setImageViewBitmap(R.id.chart_image, bitmap)
        }
        return v
    }

    private val TEXT = 0xFFFFFFFF.toInt()
    private val WARN = 0xFFFFD400.toInt()
    private val POS = 0xFF00BA7C.toInt()
    private val NEG = 0xFFF4212E.toInt()

    private val CHART_COLORS = ChartColors(
        bg = 0xFF000000.toInt(), text = TEXT, muted = 0xFF999999.toInt(), grid = 0x26FFFFFF, base = 0x59FFFFFF,
        accent = 0xFF1D9BF0.toInt(), pos = POS, neg = NEG,
    )

    private fun toJson(d: WidgetData): String = JSONObject()
        .put("month_label", d.monthLabel)
        .put("net_worth_cents", d.netWorth)
        .put("spent_cents", d.spent)
        .put("income_cents", d.income)
        .put("left_cents", d.left)
        .put("as_of", d.asOf)
        .apply { d.budgets?.let { put("budgets", JSONObject(it.json)) } }
        .apply { d.trends?.let { put("trends", JSONObject(it.json)) } }
        .put("recent", org.json.JSONArray(d.recent.map {
            JSONObject().put("id", it.id).put("date", it.date).put("name", it.name).put("category", it.category)
                .put("color", it.color).put("amount_cents", it.amount).put("pending", it.pending)
        }))
        .toString()
}
