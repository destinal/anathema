// Native x86_64 half of objc_class_variadic_test.m: a class named like the private one whose variadic methods
// rt/aot_abi.c knows by class and selector, and another class with a plain method of the same name.
// The method bodies only write down what arrived.
#import <Foundation/Foundation.h>

@interface PQLConnection : NSObject
- (NSString *)execute:(NSString *)f, ...;
- (NSString *)fetch:(NSString *)f, ...;
- (NSString *)fetchObjectOfClass:(Class)c sql:(NSString *)f, ...;
@end
@implementation PQLConnection
- (NSString *)execute:(NSString *)f, ... {
  va_list ap; va_start(ap, f); NSString *s = [[NSString alloc] initWithFormat:f arguments:ap]; va_end(ap); return s;
}
- (NSString *)fetch:(NSString *)f, ... {
  va_list ap; va_start(ap, f); NSString *s = [[NSString alloc] initWithFormat:f arguments:ap]; va_end(ap); return s;
}
- (NSString *)fetchObjectOfClass:(Class)c sql:(NSString *)f, ... {
  va_list ap; va_start(ap, f); NSString *s = [[NSString alloc] initWithFormat:f arguments:ap]; va_end(ap);
  return [NSString stringWithFormat:@"%@ %@", NSStringFromClass(c), s];
}
@end

// a subclass inherits the variadic methods
@interface PQLConnectionChild : PQLConnection
@end
@implementation PQLConnectionChild
@end

// the same selector, not variadic: the argument is any object and must arrive untouched
@interface PlainRunner : NSObject
- (NSString *)execute:(id)o;
@end
@implementation PlainRunner
- (NSString *)execute:(id)o { return [NSString stringWithFormat:@"plain %@", [o isKindOfClass:NSNumber.class] ? o : @"?"]; }
@end
