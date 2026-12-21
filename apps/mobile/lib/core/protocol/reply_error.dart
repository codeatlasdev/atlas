import 'package:atlas_mobile/core/ui/l10n.dart';

/// The reason a failed hostd reply gives, or the app's own words when it gives none ([computer]: the computer
/// refused, not a crew server).
String replyError(Map<String, dynamic> resp, {bool computer = false}) =>
    resp['error'] as String? ??
    (computer
        ? phoneL10n().mobile_app_computer_refused
        : phoneL10n().mobile_app_server_refused);
