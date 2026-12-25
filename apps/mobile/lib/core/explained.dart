/// The app's own sentence about a failure, with its sender's words ([details]) kept for "Details".
class Explained implements Exception {
  const Explained(this.message, [this.details]);
  final String message;
  final String? details;

  @override
  String toString() => message;
}
