/// The pull requests of a `merge_ready` entry (hostd `crew::merge_ready`, #1236) and what a press answers.
library;

class ReadyPr {
  const ReadyPr({
    required this.url,
    required this.number,
    required this.title,
    required this.head,
    required this.crewmateId,
    required this.crewmateName,
    required this.taskId,
    required this.canMerge,
    this.gate = 'none',
    this.checks,
    this.blocker,
    this.blockerDetail = '',
  });

  final String url;
  final int number;
  final String title;

  /// The head commit the person is shown: what a press sends.
  final String head;
  final String crewmateId;
  final String crewmateName;
  final String taskId;
  final bool canMerge;

  /// `passed`, `failed` or `none` (the profile names no gate).
  final String gate;

  /// Check runs that passed, when all did.
  final int? checks;

  /// Why it cannot be merged now (hostd's code), null when it is ready.
  final String? blocker;
  final String blockerDetail;

  bool get mergeable => canMerge && blocker == null;

  factory ReadyPr.fromJson(Map<String, dynamic> j) {
    final b = (j['blocker'] as Map?)?.cast<String, dynamic>();
    return ReadyPr(
      url: j['url'] as String? ?? '',
      number: (j['number'] as num?)?.toInt() ?? 0,
      title: j['title'] as String? ?? '',
      head: j['head'] as String? ?? '',
      crewmateId: j['crewmate_id'] as String? ?? '',
      crewmateName: j['crewmate_name'] as String? ?? '',
      taskId: j['task_id'] as String? ?? '',
      canMerge: j['can_merge'] == true,
      gate: j['gate'] as String? ?? 'none',
      checks: ((j['checks'] as Map?)?['ran'] as num?)?.toInt(),
      blocker: b?['code'] as String?,
      blockerDetail: b?['detail'] as String? ?? '',
    );
  }
}

/// `https://github.com/o/r/pull/7` as its repository and number.
({String repo, int number})? prOfUrl(String url) {
  final m = RegExp(
    r'^https://github\.com/([^/]+/[^/]+)/pull/(\d+)$',
  ).firstMatch(url);
  return m == null ? null : (repo: m[1]!, number: int.parse(m[2]!));
}
