// Private variadic methods that are only variadic in one class (rt/aot_abi.c class_varsel): revisiond died in
// -[PQLConnection execute:] and fetch: because their arguments stayed on the arm64 stack. `execute:` is also a plain
// method of other classes, so the rule goes by class and selector. Build the library for x86_64, this file for arm64,
// translate it, and compare with objc_class_variadic_test.expected.
#import <Foundation/Foundation.h>

@interface PQLConnection : NSObject
- (NSString *)execute:(NSString *)f, ...;
- (NSString *)fetch:(NSString *)f, ...;
- (NSString *)fetchObjectOfClass:(Class)c sql:(NSString *)f, ...;
@end
@interface PQLConnectionChild : PQLConnection
@end
@interface PlainRunner : NSObject
- (NSString *)execute:(id)o;
@end

int main(void) {
  @autoreleasepool {
    PQLConnection *c = [PQLConnection new];
    printf("1 %s\n", [c execute:@"pragma none"].UTF8String);
    printf("2 %s\n", [c execute:@"a = %@, b = %d", @"text", 7].UTF8String);
    printf("3 %s\n", [c fetch:@"%@ %lld %u %.2f %@", @"x", 1LL << 40, 9u, 2.5, @"y"].UTF8String);
    printf("4 %s\n", [c fetch:@"%d %d %d %d %d %d %d %d", 1, 2, 3, 4, 5, 6, 7, 8].UTF8String);
    printf("5 %s\n", [c fetchObjectOfClass:[NSString class] sql:@"id = %lld and %@", 42LL, @"z"].UTF8String);
    printf("6 %s\n", [[PQLConnectionChild new] execute:@"child %@", @"ok"].UTF8String);
    printf("7 %s\n", [[PlainRunner new] execute:@(123456789)].UTF8String);
  }
  return 0;
}
