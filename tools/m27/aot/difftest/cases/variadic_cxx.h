enum Level : int {};
struct Stream {
  int id;
  explicit Stream(int i) : id(i) {}
  void log(Level, const char *, ...);
  void logIf(unsigned long long, const char *, ...);
  void seven(unsigned, const char *, unsigned, const char *, void *, int, const char *, ...);
  static void fixed(int, const char *, ...);
  virtual void virt(int, const char *, ...);
  void hand(const char *, ...);
};
namespace ns {
void log(int, const char *, ...);
}
void print(Stream *, Level, unsigned, char *, unsigned long, unsigned long, const char *, ...);
long sum(int, ...);
